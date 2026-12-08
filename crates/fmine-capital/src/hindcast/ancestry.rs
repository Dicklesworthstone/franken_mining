//! Approval-time ancestry for source declarations used in capital decisions (BD-344).
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::dag::{ConeCut, TemporalGraph, TemporalNode};
use fmine_core::id::ObjectId;

use super::{
    ApprovalCase, Digest32, Encoder, FrozenApproval, QuadTemporalStamp, Refusal, RefusalCode,
    freeze_approval, put_stamp, sha256,
};

/// Checked declarations for the distinct source objects reachable from the approval evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalAncestry {
    pub digest: Digest32,
    pub node_count: usize,
    pub evidence: BTreeMap<String, ObjectId>,
    pub scenarios: BTreeMap<String, ObjectId>,
    pub policy: ObjectId,
}

fn invalid(message: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::TemporalConeViolation110, message)
}

/// Check every bound root at the original approval cut and anchor. Include the checked graph in
/// the action pin, so later revision of any used dependency invalidates the reviewed action.
pub fn freeze_with_ancestry<T>(
    case: &ApprovalCase<T>,
    evidence: BTreeMap<String, ObjectId>,
    scenarios: BTreeMap<String, ObjectId>,
    policy: ObjectId,
    declarations: Vec<(TemporalNode, Option<QuadTemporalStamp>)>,
) -> Result<FrozenApproval, Refusal> {
    let mut frozen = freeze_approval(case)?;
    if evidence.len() != case.approval_evidence.len()
        || scenarios.len() != case.scenarios.len()
        || evidence.len() + scenarios.len() > 256
        || declarations.len() > 4096
    {
        return Err(invalid(
            "require a root for every scenario and evidence row, at most 256 row bindings and 4096 nodes",
        ));
    }
    for scenario in &case.scenarios {
        if !scenarios.contains_key(&scenario.scenario_id) {
            return Err(invalid(format!(
                "missing root for scenario {}",
                scenario.scenario_id
            )));
        }
    }
    let mut stamps = BTreeMap::new();
    let graph = TemporalGraph::new(declarations.into_iter().map(|(n, s)| {
        if let Some(s) = s {
            stamps.insert(n.id, s);
        }
        n
    }))
    .map_err(|e| e.refusal())?;
    let cut = ConeCut {
        decision_ns: case.approval_as_of_ns,
        anchor: case.approval_anchor.clone(),
    };
    let mut used = BTreeSet::new();
    let mut available = BTreeMap::new();
    let roots: BTreeSet<_> = evidence
        .values()
        .chain(scenarios.values())
        .copied()
        .chain([policy])
        .collect();
    let mut enc = Encoder::new_frame(*b"BACL", 1);
    enc.put_str(&policy.to_string());
    for bindings in [&evidence, &scenarios] {
        enc.put_u64(bindings.len() as u64);
        for (label, id) in bindings {
            enc.put_str(label);
            enc.put_str(&id.to_string());
        }
    }
    enc.put_u64(roots.len() as u64);
    for id in roots {
        let cone = graph.check(id, &cut).map_err(|e| e.refusal())?;
        available.insert(id, cone.available_at(&id));
        used.extend(cone.nodes().iter().copied());
        enc.put_bytes(&cone.digest().0);
    }
    for ev in &case.approval_evidence {
        let id = *evidence
            .get(&ev.evidence_id)
            .ok_or_else(|| invalid(format!("missing root for evidence {}", ev.evidence_id)))?;
        let node = graph
            .node(&id)
            .ok_or_else(|| invalid("missing checked root"))?;
        let record = ev.stamp.record_time();
        if available.get(&id).copied().flatten() != Some(ev.stamp.availability_time())
            || !node.recorded_at.as_ref().is_some_and(|r| {
                r.cell() == record.cell()
                    && r.seq() == record.seq()
                    && r.wall_ns() == record.wall_ns()
            })
            || stamps.get(&id).is_some_and(|s| {
                s.physical_valid_time() != ev.stamp.physical_valid_time()
                    || s.collection_time() != ev.stamp.collection_time()
            })
        {
            return Err(invalid(format!(
                "root {id} disagrees with timestamps of approval evidence {}",
                ev.evidence_id
            )));
        }
    }
    if graph.nodes().count() != used.len() {
        return Err(invalid("unbound node outside the approval ancestry"));
    }
    enc.put_u64(stamps.len() as u64);
    for (id, stamp) in stamps {
        let node = graph
            .node(&id)
            .ok_or_else(|| invalid("missing stamped node"))?;
        if node.kind != fmine_claim::dag::NodeKind::Observation
            || node.recorded_at.as_ref() != Some(stamp.record_time())
            || node.availability
                != (fmine_claim::dag::Availability::Source {
                    available_at: Some(stamp.availability_time()),
                })
        {
            return Err(invalid(format!(
                "observation stamp disagrees with declared node {id}"
            )));
        }
        enc.put_str(&id.to_string());
        put_stamp(&mut enc, &stamp);
    }
    let digest = sha256(&enc.finish());
    let mut pin = Encoder::new_frame(*b"BTAP", 2);
    pin.put_bytes(&frozen.digest.0);
    pin.put_bytes(&digest.0);
    frozen.digest = sha256(&pin.finish());
    frozen.ancestry = Some(ApprovalAncestry {
        digest,
        node_count: used.len(),
        evidence,
        scenarios,
        policy,
    });
    Ok(frozen)
}
