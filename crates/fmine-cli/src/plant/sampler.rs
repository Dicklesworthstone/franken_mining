//! DESIGN: bounded IO for the matched sampler/reference audit; calculation belongs to plant.
//! Determinism: DeterministicPerIsa

use super::*;
use fmine_plant::measurements::sampler::correlated as sampler;

pub(super) fn execute(input: &Path, root: &Path) -> Envelope {
    let run = || -> Result<Envelope, Refusal> {
        let (text, source) = worksheet_input::read(
            &root.join(input),
            "plant sampler audit worksheet",
            sampler::MAX_BYTES,
        )?;
        let result = sampler::evaluate(&text, &source)?;
        let mut envelope = match result.refusal() {
            Some(refusal) => Envelope::refused("plant sampler-audit", refusal.clone(), actions()),
            None => Envelope::ok("plant sampler-audit", String::new(), vec![]),
        };
        envelope.payload_json = result.to_json();
        envelope.rendered_markdown = Some(result.to_markdown());
        Ok(envelope)
    };
    let mut envelope = run()
        .unwrap_or_else(|refusal| Envelope::refused("plant sampler-audit", refusal, actions()));
    envelope.no_claim = Some(sampler::NO_CLAIM);
    envelope
}
