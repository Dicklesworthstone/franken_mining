//! DESIGN (BD-345): one bounded equality grammar shared by cited checking and additive queries.
//! Known subject names and citation spans are supplied by the caller; this parser never creates a Claim.

use super::{BasisTok, PeriodTok, Span, Token, UnitTok};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Metric {
    Aisc,
    Tcc,
    C1,
    CostOfSales,
    Production,
    CopperProduction,
    Sales,
    ProcessedGrade,
    Recovery,
    TotalCapex,
    SustainingCapex,
    ProjectCapex,
    CopperSales,
}

impl Metric {
    #[must_use]
    pub const fn rate(self) -> bool {
        matches!(self, Self::Aisc | Self::Tcc | Self::C1 | Self::CostOfSales)
    }

    #[must_use]
    pub const fn capex(self) -> bool {
        matches!(
            self,
            Self::TotalCapex | Self::SustainingCapex | Self::ProjectCapex
        )
    }
}

pub struct Context {
    pub subjects: Vec<String>,
    pub metrics: Vec<Metric>,
    pub periods: Vec<PeriodTok>,
    pub bases: Vec<BasisTok>,
    pub units: Vec<UnitTok>,
    pub numbers: usize,
    pub supported: bool,
}

fn erase(text: &mut String, span: Span) {
    if text.get(span.0..span.1).is_some() {
        text.replace_range(span.0..span.1, &" ".repeat(span.1 - span.0));
    }
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// A maximal run of non-whitespace text still present, linked to the runs before and after it.
#[derive(Debug, Clone, Copy)]
struct Run {
    start: usize,
    end: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

fn runs_of(text: &str) -> Vec<Run> {
    let mut spans: Vec<Span> = Vec::new();
    for (i, c) in text.char_indices().filter(|(_, c)| !c.is_whitespace()) {
        match spans.last_mut() {
            Some(last) if last.1 == i => last.1 = i + c.len_utf8(),
            _ => spans.push((i, i + c.len_utf8())),
        }
    }
    let n = spans.len();
    let link = |(i, (start, end)): (usize, Span)| Run {
        start,
        end,
        prev: i.checked_sub(1),
        next: (i + 1 < n).then_some(i + 1),
    };
    spans.into_iter().enumerate().map(link).collect()
}

/// The phrase at `start`, a char boundary in `run`: no word character before it, its parts in order with
/// whitespace between them, and no word character after. Returns the end and the run holding the last part.
fn match_at(
    text: &str,
    runs: &[Run],
    mut run: usize,
    start: usize,
    parts: &[&str],
) -> Option<(usize, usize)> {
    if text[..start].chars().next_back().is_some_and(word) {
        return None;
    }
    let mut end = start;
    for (n, part) in parts.iter().enumerate() {
        if n != 0 {
            // At least one whitespace character must follow, and all of it is skipped: the next run's start.
            if end != runs[run].end {
                return None;
            }
            run = runs[run].next?;
            end = runs[run].start;
        }
        if !text.get(end..)?.starts_with(part) {
            return None;
        }
        end += part.len();
    }
    (!text[end..].chars().next().is_some_and(word)).then_some((end, run))
}

/// Takes the erased `[start, end)`, which begins in run `first` and ends in run `last`, out of the run list.
/// Returns the nearest runs that end at or before `start` and start at or after `end`.
fn cut(
    runs: &mut Vec<Run>,
    first: usize,
    (start, end): Span,
    last: usize,
) -> (Option<usize>, Option<usize>) {
    let (before, after, last_end) = (runs[first].prev, runs[last].next, runs[last].end);
    let left = (start > runs[first].start).then_some(first);
    let right = (end < last_end).then(|| {
        if left == Some(last) {
            runs.push(Run {
                start: end,
                end: last_end,
                prev: None,
                next: None,
            });
            runs.len() - 1
        } else {
            last
        }
    });
    if let Some(l) = left {
        runs[l].end = start;
    }
    if let Some(r) = right {
        runs[r].start = end;
        runs[r].end = last_end;
    }
    let chain: Vec<usize> = [before, left, right, after].into_iter().flatten().collect();
    if let (Some(&head), true) = (chain.first(), before.is_none()) {
        runs[head].prev = None;
    }
    if let (Some(&tail), true) = (chain.last(), after.is_none()) {
        runs[tail].next = None;
    }
    for pair in chain.windows(2) {
        runs[pair[0]].next = Some(pair[1]);
        runs[pair[1]].prev = Some(pair[0]);
    }
    (left.or(before), right.or(after))
}

/// Exact whole words with flexible whitespace; matching never consumes an unregistered qualifier.
///
/// DESIGN: each match is the leftmost in the text as it stands after the previous erasure, so blanking a match
/// can join the words around it into another (`a b` twice in `a a b b`). Rescanning from the start after every
/// erasure made one statement cost O(length x matches). Here a forward scan never goes back. An erasure can only
/// newly admit a match that bridges the blank with a gap or ends where it starts; that match's first part ends
/// one of the `parts` runs nearest before it, so only those starts are retried. The reference in the tests is
/// the old rescanning form.
fn erase_phrase(text: &mut String, phrase: &str) -> usize {
    let parts: Vec<&str> = phrase.split_whitespace().collect();
    let Some(first_len) = parts.first().map(|p| p.len()) else {
        return 0;
    };
    let mut runs = runs_of(text);
    // Every start before `(scan, at)` has been tried against the text as it now stands.
    let mut scan = (!runs.is_empty()).then_some(0);
    let mut at = runs.first().map_or(0, |r| r.start);
    let mut retry: Vec<(usize, usize)> = Vec::new();
    let mut count = 0;
    loop {
        let retried = retry
            .iter()
            .filter(|&&(_, start)| text.is_char_boundary(start))
            .filter_map(|&(run, start)| {
                match_at(text, &runs, run, start, &parts).map(|m| (run, start, m))
            })
            .min_by_key(|&(_, start, _)| start);
        let found = retried.or_else(|| {
            while let Some(run) = scan {
                let mut p = at.max(runs[run].start);
                while p < runs[run].end {
                    if let Some(m) = match_at(text, &runs, run, p, &parts) {
                        return Some((run, p, m));
                    }
                    p += text[p..].chars().next().map_or(1, char::len_utf8);
                }
                scan = runs[run].next;
                at = scan.map_or(0, |n| runs[n].start);
            }
            None
        });
        let Some((run, start, (end, last))) = found else {
            break;
        };
        erase(text, (start, end));
        count += 1;
        let (before, after) = cut(&mut runs, run, (start, end), last);
        if scan.is_some() && end > at {
            scan = after;
            at = after.map_or(0, |n| runs[n].start);
        }
        retry.clear();
        let mut r = before;
        for _ in 0..parts.len() {
            let Some(i) = r else { break };
            // A start before the run would take in the whitespace before it, which no part holds.
            if let Some(s) = runs[i].end.checked_sub(first_len) {
                retry.push((i, s));
            }
            r = runs[i].prev;
        }
    }
    count
}

/// Recognizes the existing one-number equality language; unsupported residual prose stays unsupported.
#[must_use]
pub fn context(text: &str, tokens: &[Token], citations: &[Span], subjects: &[String]) -> Context {
    let mut rest = text.to_ascii_lowercase();
    let mut c = Context {
        subjects: Vec::new(),
        metrics: Vec::new(),
        periods: Vec::new(),
        bases: Vec::new(),
        units: Vec::new(),
        numbers: 0,
        supported: false,
    };
    for token in tokens {
        match token {
            Token::Basis { kind, .. } => c.bases.push(*kind),
            Token::Period { kind, .. } => c.periods.push(*kind),
            Token::Unit { kind, .. } => c.units.push(*kind),
            Token::Number(n) => {
                c.numbers += 1;
                if let Some(u) = n.unit {
                    c.units.push(u);
                }
            }
            Token::UnsupportedNumber { .. } => c.numbers += 1,
        }
        erase(&mut rest, token.span());
    }
    for &span in citations {
        erase(&mut rest, span);
    }
    for subject in subjects {
        for _ in 0..erase_phrase(&mut rest, subject) {
            c.subjects.push(subject.clone());
        }
    }
    // A named metal narrows the generic cost-of-sales predicate to its registered unit.
    for (phrase, units) in [
        (
            "gold cost of sales",
            [UnitTok::UsdPerOz, UnitTok::DollarPerOz],
        ),
        (
            "copper cost of sales",
            [UnitTok::UsdPerLb, UnitTok::DollarPerLb],
        ),
    ] {
        if !c.units.is_empty() && c.units.iter().all(|unit| units.contains(unit)) {
            for _ in 0..erase_phrase(&mut rest, phrase) {
                c.metrics.push(Metric::CostOfSales);
            }
        }
    }
    for (label, m) in [
        ("total capital expenditures", Metric::TotalCapex),
        ("total capital expenditure", Metric::TotalCapex),
        ("total capex", Metric::TotalCapex),
        (
            "minesite sustaining capital expenditures",
            Metric::SustainingCapex,
        ),
        (
            "minesite sustaining capital expenditure",
            Metric::SustainingCapex,
        ),
        ("minesite sustaining capex", Metric::SustainingCapex),
        ("project capital expenditures", Metric::ProjectCapex),
        ("project capital expenditure", Metric::ProjectCapex),
        ("project capex", Metric::ProjectCapex),
        ("all-in sustaining costs", Metric::Aisc),
        ("all in sustaining costs", Metric::Aisc),
        ("total cash costs", Metric::Tcc),
        ("copper c1 cash costs", Metric::C1),
        ("c1 cash costs", Metric::C1),
        ("copper c1", Metric::C1),
        ("c1", Metric::C1),
        ("cost of sales", Metric::CostOfSales),
        ("copper production", Metric::CopperProduction),
        ("copper produced", Metric::CopperProduction),
        ("copper sales", Metric::CopperSales),
        ("copper sold", Metric::CopperSales),
        ("gold production", Metric::Production),
        ("gold produced", Metric::Production),
        ("gold sales", Metric::Sales),
        ("gold sold", Metric::Sales),
        ("processed grade", Metric::ProcessedGrade),
        ("head grade", Metric::ProcessedGrade),
        ("recovery rate", Metric::Recovery),
        ("recovery", Metric::Recovery),
        ("production", Metric::Production),
        ("sales", Metric::Sales),
        ("aisc", Metric::Aisc),
        ("tcc", Metric::Tcc),
    ] {
        for _ in 0..erase_phrase(&mut rest, label) {
            c.metrics.push(m);
        }
    }
    for label in ["close to", "approximately", "about"] {
        erase_phrase(&mut rest, label);
    }
    let words: Vec<_> = rest
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ':' | '.' | ';'))
        .filter(|s| !s.is_empty())
        .collect();
    c.supported = words
        .iter()
        .filter(|&&w| matches!(w, "is" | "was" | "equals" | "="))
        .count()
        == 1
        && words.iter().all(|&w| {
            matches!(
                w,
                "is" | "was"
                    | "equals"
                    | "="
                    | "for"
                    | "in"
                    | "of"
                    | "the"
                    | "on"
                    | "an"
                    | "a"
                    | "basis"
                    | "reported"
            )
        });
    c
}

#[cfg(test)]
mod tests {
    use super::{erase, erase_phrase, word};

    #[test]
    fn copper_sales_phrases_are_not_reinterpreted_as_generic_gold_sales() {
        for metric in ["copper sales", "copper sold"] {
            for unit in ["Mlb", "million pounds", "million lb"] {
                let draft = format!("Example Mine Q2 2030 attributable {metric} is 100 {unit}.");
                let context = super::context(
                    &draft,
                    &super::super::tokenize(&draft),
                    &[],
                    &["example mine".to_string()],
                );
                assert!(context.supported, "{draft}");
                assert_eq!(context.metrics, [super::Metric::CopperSales]);
                assert_eq!(context.numbers, 1);
            }
        }
    }

    /// The rescanning form `erase_phrase` replaced, kept verbatim as the reference.
    fn reference(text: &mut String, phrase: &str) -> usize {
        if phrase.trim().is_empty() {
            return 0;
        }
        let mut count = 0;
        loop {
            let found = text.char_indices().find_map(|(start, _)| {
                if text[..start].chars().next_back().is_some_and(word) {
                    return None;
                }
                let mut end = start;
                for (n, part) in phrase.split_whitespace().enumerate() {
                    if n != 0 {
                        let before = end;
                        while let Some(c) = text[end..].chars().next().filter(|c| c.is_whitespace())
                        {
                            end += c.len_utf8();
                        }
                        if before == end {
                            return None;
                        }
                    }
                    if !text.get(end..)?.starts_with(part) {
                        return None;
                    }
                    end += part.len();
                }
                (!text[end..].chars().next().is_some_and(word)).then_some((start, end))
            });
            let Some(span) = found else {
                break;
            };
            erase(text, span);
            count += 1;
        }
        count
    }

    fn both(text: &str, phrase: &str) -> (usize, String) {
        let (mut fast, mut slow) = (text.to_string(), text.to_string());
        let got = (erase_phrase(&mut fast, phrase), fast);
        let want = (reference(&mut slow, phrase), slow);
        assert_eq!(got, want, "text {text:?}, phrase {phrase:?}");
        got
    }

    #[test]
    fn test_erase_phrase_keeps_matches_that_erasure_creates() {
        // Blanking the inner match joins the outer words: two matches, as before.
        assert_eq!(both("a a b b", "a b").0, 2);
        // A phrase ending in a non-word character: the erased second copy frees the first's end.
        assert_eq!(both("Inc.Inc.", "Inc.").0, 2);
        assert_eq!(both("total  total capex\tcapex x", "total capex").0, 2);
        assert_eq!(
            both("all-in sustaining costs", "all-in   sustaining costs"),
            (1, " ".repeat(23))
        );
        // After the first erasure, at 5, two starts match at once: 0 (ending at 5) and 3 (bridging to 13).
        // The leftmost is taken, so the last `a,` stays.
        assert_eq!(
            both("a, a,a, a, a,", "a, a,"),
            (2, format!("{}a,", " ".repeat(11)))
        );
        assert_eq!(both("aisc, aisc;aisc", "aisc").0, 3);
        assert_eq!(both("xaisc aiscx aisc_", "aisc").0, 0);
        assert_eq!(both("", "aisc").0, 0);
        assert_eq!(both("aisc", " \t ").0, 0);
    }

    /// `cases` random texts of up to `max_len` characters and phrases of one to three parts, each against the
    /// reference.
    fn random_cases(alphabet: &[char], parts: &[&str], max_len: usize, cases: usize) {
        const GAPS: [&str; 3] = [" ", "  ", "\t"];
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % n as u64).expect("small")
        };
        for _ in 0..cases {
            let text: String = (0..next(max_len + 1))
                .map(|_| alphabet[next(alphabet.len())])
                .collect();
            let mut phrase = String::new();
            for n in 0..1 + next(3) {
                if n != 0 {
                    phrase.push_str(GAPS[next(GAPS.len())]);
                }
                phrase.push_str(parts[next(parts.len())]);
            }
            both(&text, &phrase);
        }
    }

    #[test]
    fn test_erase_phrase_matches_the_rescanning_reference() {
        let wide = [
            'a', 'b', 'c', 'A', '1', '_', '.', ',', '-', '(', 'é', ' ', ' ', '\t', '\u{a0}',
            '\u{2003}',
        ];
        random_cases(
            &wide,
            &["a", "b", "ab", "a-b", "c.", "é", "b,", "(a", "1"],
            40,
            100_000,
        );
        // Few letters and parts that end in punctuation, so erasures often admit several matches at once.
        random_cases(&['a', ',', ' '], &["a", "a,", ","], 16, 100_000);
    }

    #[test]
    fn test_erase_phrase_finishes_on_two_megabyte_statements() {
        // About 2 MB each, every phrase repeated: rescanning from the start costs length x matches here.
        let mut text = "c1 cash costs ".repeat(150_000);
        assert_eq!(erase_phrase(&mut text, "c1 cash costs"), 150_000);
        assert!(text.bytes().all(|b| b == b' '));
        let mut text = "aisc ".repeat(400_000);
        assert_eq!(erase_phrase(&mut text, "aisc"), 400_000);
    }
}
