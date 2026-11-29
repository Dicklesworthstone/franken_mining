//! `fmine lint` over the synthetic lane's claim snapshot (`fmine_public::run_synthetic_assurance`): statement spans,
//! claim links, cited and discovery verdicts (`fmine_public::lint`), and the per-draft [`EqualityTargets`] that the
//! `--as-of` checks share. A draft is up to 4 MiB of untrusted text.
//!
//! Input: a selector byte, then the draft (lossy UTF-8). Bit 0 of the selector picks discovery, and the rest offsets
//! the claims sampled below. `fmine:#` and one to three digits become `fmine:` and the id of that claim (mod the
//! snapshot's size), so a mutation can cite any claim. Statement spans must come in order without overlapping, on
//! UTF-8 boundaries. So must the findings, each non-empty with `raw` the text of its span. The report must come out
//! the same twice. One `EqualityTargets` is asked about the first six findings' spans and two spans built from the
//! input's last four bytes, against every claim in reverse order. Its answer must be a fresh one's on every yes,
//! every claim the draft cites and a stride sample of four others.
#![no_main]

use std::sync::OnceLock;

use fmine_public::key::KeyedCell;
use fmine_public::lint::{
    EqualityTargets, equality_target, lint_cited, lint_discover, statement_spans,
};
use libfuzzer_sys::fuzz_target;

fn claims() -> &'static [KeyedCell] {
    static CLAIMS: OnceLock<Vec<KeyedCell>> = OnceLock::new();
    CLAIMS.get_or_init(|| {
        let report = fmine_public::run_synthetic_assurance(&[]).expect("synthetic snapshot");
        report.public_claims.cells.into_values().collect()
    })
}

/// The draft with each `fmine:#n` replaced by `fmine:` and the id of claim `n` mod the snapshot's size.
fn cite(text: &str, claims: &[KeyedCell]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("fmine:#") {
        out.push_str(&rest[..at + 6]);
        let tail = &rest[at + 7..];
        let digits = tail.bytes().take(3).take_while(u8::is_ascii_digit).count();
        match tail[..digits].parse::<usize>() {
            Ok(n) => out.push_str(&claims[n % claims.len()].claim.claim_id.to_string()),
            Err(_) => out.push('#'),
        }
        rest = &tail[digits..];
    }
    out.push_str(rest);
    out
}

fn check_spans(text: &str, spans: impl IntoIterator<Item = (usize, usize)>, what: &str) {
    let mut last = 0;
    for (start, end) in spans {
        assert!(
            last <= start && start <= end && end <= text.len(),
            "{what} {start}..{end} after {last}"
        );
        assert!(
            text.is_char_boundary(start) && text.is_char_boundary(end),
            "{what} {start}..{end}"
        );
        last = end;
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    let claims = claims();
    let draft = cite(&String::from_utf8_lossy(rest), claims);
    check_spans(&draft, statement_spans(&draft), "statement");

    let run = if selector & 1 == 0 {
        lint_cited
    } else {
        lint_discover
    };
    let report = run(&draft, claims);
    check_spans(&draft, report.findings.iter().map(|f| f.span), "finding");
    for f in &report.findings {
        assert!(f.span.0 < f.span.1, "empty finding {:?}", f.span);
        assert_eq!(f.raw, draft[f.span.0..f.span.1], "finding {:?}", f.span);
    }
    assert_eq!(report.to_json(), run(&draft, claims).to_json());

    // The shared cache answers every claim, so its state has seen many questions; the fresh answer, which costs a
    // parse each, is checked for every yes, every cited claim and a stride sample of four others.
    let mut spans: Vec<(usize, usize)> = report.findings.iter().take(6).map(|f| f.span).collect();
    for &[at, width] in rest[rest.len().saturating_sub(4)..].as_chunks::<2>().0 {
        let start = usize::from(at) * draft.len() / 256;
        let end = (start + 1 + usize::from(width % 24)).min(draft.len());
        spans.push((start, end));
    }
    let step = claims.len().div_ceil(4);
    let offset = usize::from(selector >> 1) % step;
    let mut shared = EqualityTargets::new(&draft);
    for &span in spans.iter().rev() {
        for (i, c) in claims.iter().enumerate().rev() {
            let got = shared.get(span, c);
            let id = c.claim.claim_id.to_string();
            if got.is_some() || i % step == offset || draft.contains(&id) {
                assert_eq!(
                    got,
                    equality_target(&draft, span, c),
                    "{span:?} against {id}"
                );
            }
        }
    }
});
