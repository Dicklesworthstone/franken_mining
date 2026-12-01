//! DESIGN: bounded IO for the plant owner's declared geomet coverage report (BD-300).
//! Determinism: Exact

use super::*;
use fmine_plant::cards::coverage::worksheet;

pub(super) fn execute(input: &Path, root: &Path) -> Envelope {
    let run = || -> Result<Envelope, Refusal> {
        let (text, source) = worksheet_input::read(
            &root.join(input),
            "geomet coverage worksheet",
            worksheet::MAX_BYTES,
        )?;
        match worksheet::evaluate(&text, &source) {
            Ok(result) => {
                let mut envelope = Envelope::ok("plant coverage", result.to_json(), vec![]);
                envelope.rendered_markdown = Some(result.to_markdown());
                Ok(envelope)
            }
            Err(refusal) => {
                let payload = worksheet::refusal_json(&text, &source, &refusal);
                let mut envelope = Envelope::refused("plant coverage", refusal, actions());
                envelope.payload_json = payload;
                Ok(envelope)
            }
        }
    };
    let mut envelope =
        run().unwrap_or_else(|refusal| Envelope::refused("plant coverage", refusal, actions()));
    envelope.no_claim = Some(worksheet::NO_CLAIM);
    envelope
}
