//! The draft tokenizer behind `fmine lint` (`fmine_io::numtok::tokenize`) and the equality grammar over its tokens
//! (`fmine_io::numtok::equality::context`). A draft is up to 4 MiB of untrusted text.
//!
//! Input: a selector byte, then the draft (lossy UTF-8). Tokens must come in order without overlapping, each span
//! a non-empty pair of UTF-8 boundaries in the input, and a number's `raw` must be the text of its span. A number's
//! value and step share a scale, the step is a power of ten and the value is a whole multiple of it (precision
//! comes only from printed digits), and the same holds for a range's upper end. Accounting parentheses never give a
//! positive value, and `percent` means the percent unit. The equality grammar then runs over the tokens, with every
//! other number's span (or, by selector, spans built from the input bytes) as citations. Both must come out the same
//! twice.
#![no_main]

use fmine_io::numtok::equality::context;
use fmine_io::numtok::{Dec, Span, Token, UnitTok, tokenize};
use libfuzzer_sys::fuzz_target;

const SUBJECTS: [&str; 3] = ["Barrick", "Loulo-Gounkoto", "Nevada Gold Mines"];

fn check_dec(value: Dec, step: Dec, raw: &str) {
    assert_eq!(value.scale, step.scale, "{raw:?}: {value:?} {step:?}");
    assert!(step.mantissa > 0, "{raw:?}: step {step:?}");
    let mut p = step.mantissa;
    while p % 10 == 0 {
        p /= 10;
    }
    assert_eq!(p, 1, "{raw:?}: step {step:?} is not a power of ten");
    assert_eq!(
        value.mantissa % step.mantissa,
        0,
        "{raw:?}: {value:?} off the {step:?} grid"
    );
}

fn check(text: &str, tokens: &[Token]) {
    let mut last = 0;
    for token in tokens {
        let (start, end) = token.span();
        assert!(
            last <= start && start < end && end <= text.len(),
            "{token:?} after {last}"
        );
        assert!(text.is_char_boundary(start) && text.is_char_boundary(end));
        last = end;
        match token {
            Token::Number(n) => {
                assert_eq!(n.raw, text[start..end]);
                check_dec(n.value, n.step, &n.raw);
                assert_eq!(n.range_with.is_some(), n.range_step.is_some(), "{n:?}");
                if let (Some(v), Some(s)) = (n.range_with, n.range_step) {
                    check_dec(v, s, &n.raw);
                }
                assert!(!n.paren_negative || n.value.mantissa <= 0, "{n:?}");
                assert_eq!(n.percent, n.unit == Some(UnitTok::Percent), "{n:?}");
            }
            Token::UnsupportedNumber { raw, .. } => assert_eq!(raw, &text[start..end]),
            Token::Basis { .. } | Token::Period { .. } | Token::Unit { .. } => {}
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    let text = String::from_utf8_lossy(rest);
    let tokens = tokenize(&text);
    check(&text, &tokens);
    assert_eq!(tokens, tokenize(&text));
    let citations: Vec<Span> = if selector & 1 == 0 {
        tokens
            .iter()
            .filter(|t| matches!(t, Token::Number(_)))
            .step_by(2)
            .map(Token::span)
            .collect()
    } else {
        rest.chunks_exact(2)
            .take(8)
            .map(|p| (usize::from(p[0]), usize::from(p[0]) + usize::from(p[1])))
            .collect()
    };
    let subjects: Vec<String> = SUBJECTS
        .iter()
        .take(usize::from(selector >> 1) % 4)
        .map(|s| (*s).to_string())
        .collect();
    let a = context(&text, &tokens, &citations, &subjects);
    let b = context(&text, &tokens, &citations, &subjects);
    assert_eq!(
        (
            a.subjects,
            a.metrics,
            a.periods,
            a.bases,
            a.units,
            a.numbers,
            a.supported
        ),
        (
            b.subjects,
            b.metrics,
            b.periods,
            b.bases,
            b.units,
            b.numbers,
            b.supported
        )
    );
});
