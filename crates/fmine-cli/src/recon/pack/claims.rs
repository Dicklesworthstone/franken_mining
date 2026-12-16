//! DESIGN (bd-1k70.4). Exact, conditional quantities on one checked project stream.
//! Determinism: BitwisePortable

use fmine_claim::{
    AdditivityClass, Claim, ClaimId, Confidentiality, Representation, SpatialSupport,
};
use fmine_evidence::{EpistemicStatus, EvidenceClass, KnowledgeState, KuKind};

use super::{
    CheckedQuarter, Digest32, ExactQty, Refusal, SourceAnchor, fraction, input_error, physical,
    quote,
};

type Amount = Claim<ExactQty>;

pub(crate) struct F2Claims {
    inputs: [Amount; 4],
    delivery: Amount,
    pub ratio: Amount,
}

// DESIGN. Exactness describes the arithmetic on the declarations. No measurement
// error model, decision eligibility or observation clock is inferred from the pack.
fn claim(
    key: &str,
    value: ExactQty,
    additivity: AdditivityClass,
    parents: Vec<ClaimId>,
    anchor: SourceAnchor,
) -> Result<Amount, Refusal> {
    let amount = Claim::new(
        key,
        value,
        &fraction(value),
        Representation::Deterministic,
        SpatialSupport::PeriodAggregate,
        additivity,
        EvidenceClass::Assumed,
        EpistemicStatus::KnownUnknown(KuKind::Parametric),
        KnowledgeState::Estimated,
        Confidentiality::internal(),
        Vec::new(),
        parents,
        vec![anchor],
    );
    amount.check_id()?;
    Ok(amount)
}

impl CheckedQuarter<'_> {
    pub(crate) fn f2_claims(
        &self,
        worksheet: Digest32,
        registry: Digest32,
    ) -> Result<F2Claims, Refusal> {
        use AdditivityClass::{ExtensiveAdditive, IntensiveWeighted};
        let b = &self.balance;
        let leaf = |field: &str, value| {
            let line = self
                .source
                .get(field)
                .ok_or_else(|| input_error(format!("missing {field}")))?
                .line;
            // A file move must preserve the identity used by the retained journal copy.
            let anchor = SourceAnchor::new(
                format!("sha256:{worksheet}"),
                worksheet.0,
                format!("{} {field} line {line}", b.quarter),
            );
            claim(field, value, ExtensiveAdditive, vec![], anchor)
        };
        let gc = leaf("grade_control_au_kg", b.gc)?;
        let opening = leaf("opening_au_kg", b.opening)?;
        let closing = leaf("closing_au_kg", b.closing)?;
        let mill = leaf("mill_feed_au_kg", b.mill)?;
        let [_, f2, _] = self.report.rows.as_slice() else {
            return Err(physical("incomplete gold pack comparison"));
        };
        let rule = SourceAnchor::new("registries/ffactors.toml", registry.0, &f2.registry_key);
        let delivery = claim(
            "delivered_au_kg",
            b.delivered,
            ExtensiveAdditive,
            vec![gc.claim_id, opening.claim_id, closing.claim_id],
            rule.clone(),
        )?;
        let ratio = claim(
            &f2.registry_key,
            self.f2,
            IntensiveWeighted,
            vec![mill.claim_id, delivery.claim_id],
            rule,
        )?;
        Ok(F2Claims {
            inputs: [gc, opening, closing, mill],
            delivery,
            ratio,
        })
    }
}

impl F2Claims {
    pub(crate) fn delivery_id(&self) -> ClaimId {
        self.delivery.claim_id
    }

    pub(crate) fn json(&self) -> String {
        let nodes = self.inputs.iter().chain([&self.delivery, &self.ratio]).map(|c| {
            let parents = c.parents.iter().map(|id| quote(&id.to_string())).collect::<Vec<_>>().join(",");
            let anchor = &c.anchors[0];
            format!(
                r#"{{"id":"{}","key":{},"exact":{},"parents":[{parents}],"artifact":{},"sha256":"{}","locator":{}}}"#,
                c.claim_id, quote(&c.metric_key), quote(c.value_tag()),
                quote(&anchor.artifact_path), Digest32(anchor.artifact_sha256), quote(&anchor.locator),
            )
        }).collect::<Vec<_>>().join(",");
        format!(
            r#"{{"root":"{}","evidence":"assumed","calibration":"uncalibrated","confidentiality":"internal","knowledge":"estimated","epistemic":"known_unknown_parametric","nodes":[{nodes}]}}"#,
            self.ratio.claim_id,
        )
    }
}
