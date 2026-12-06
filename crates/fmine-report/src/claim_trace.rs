//! Canonical public Claim views and deterministic traces through the retained parents.

use std::collections::{BTreeMap, BTreeSet};

use fmine_claim::{Claim, ClaimId, inspection::public_inspection};
use fmine_evidence::Refusal;

use crate::escape_json_str;

pub struct Node {
    parents: Vec<ClaimId>,
    anchored: bool,
    pub json: String,
    pub why: String,
}

impl Node {
    pub fn from_claim<T>(
        claim: &Claim<T>,
        category: &str,
        value: &str,
        interpretation: &str,
    ) -> Result<Self, Refusal> {
        let view = public_inspection(claim, category, value, interpretation)?;
        Ok(Self {
            parents: claim.parents.clone(),
            anchored: !claim.anchors.is_empty(),
            json: view.json,
            why: view.why,
        })
    }
}

fn js(text: &str) -> String {
    format!("\"{}\"", escape_json_str(text))
}

fn ids(values: BTreeSet<ClaimId>) -> String {
    values
        .into_iter()
        .map(|id| js(&id.to_string()))
        .collect::<Vec<_>>()
        .join(",")
}

pub fn trace(id: ClaimId, nodes: &BTreeMap<ClaimId, Node>, scope: &str, boundary: &str) -> String {
    let (mut visited, mut unresolved, mut unanchored) =
        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    let mut pending = vec![id];
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        match nodes.get(&id) {
            Some(node) => {
                pending.extend(node.parents.iter().copied());
                if node.parents.is_empty() && !node.anchored {
                    unanchored.insert(id);
                }
            }
            None => {
                unresolved.insert(id);
            }
        }
    }
    let graph = visited
        .iter()
        .filter_map(|id| nodes.get(id).map(|node| node.json.as_str()))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"schema\":\"fmine.claim.trace.v1\",\"scope\":{},\"root\":{},\"complete_for_claim\":{},\"nodes\":[{graph}],\"unresolved_parents\":[{}],\"unanchored_leaves\":[{}],\"boundary\":{}}}",
        js(scope),
        js(&id.to_string()),
        unresolved.is_empty() && unanchored.is_empty(),
        ids(unresolved),
        ids(unanchored),
        js(boundary),
    )
}
