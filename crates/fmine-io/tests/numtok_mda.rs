//! DESIGN (bd-vnik.1). This measures agreement with one reading. It cannot establish
//! independent agreement or verify a Claim. Keep issuer prose out of the fixture and logs.
//! To recover the local TSV from the registered originals, run from the repository root:
//! ```text
//! python3 -IB - <<'PY'
//! import hashlib, pathlib, subprocess, tomllib
//! root = pathlib.Path("corpus_of_input_docs")
//! reg = tomllib.loads(pathlib.Path("registries/sources/barrick.toml").read_text())
//! pins = {d["file"]: d["sha256"] for d in reg["document"]}
//! pages = {}
//! lines = []
//! for line in pathlib.Path("fixtures/fmine-io/numtok_mda.tsv").read_text().splitlines():
//!     if line.startswith("#"): continue
//!     doc, page, first, size, sha, *_ = line.split("\t")
//!     if doc not in pages:
//!         pdf = (root / "downloaded/mine_stats" / doc).read_bytes()
//!         assert hashlib.sha256(pdf).hexdigest() == pins[doc]
//!         pages[doc] = subprocess.check_output(["pdftotext","-","-"],input=pdf).decode().split("\f")
//!     words = pages[doc][int(page)-1].split()
//!     s = " ".join(words[int(first):int(first)+int(size)])
//!     assert hashlib.sha256(s.encode()).hexdigest() == sha
//!     lines.append("\t".join((doc,page,sha,s))+"\n")
//! out = root / "labelled/lint_sentences.tsv"
//! out.parent.mkdir(exist_ok=True)
//! with out.open("x", encoding="utf-8", newline="\n") as f: f.writelines(lines)
//! PY
//! ```

use fmine_core::hash::sha256;
use fmine_io::numtok::{Dec, PeriodTok, Token, tokenize};
use std::{collections::BTreeSet, fs, path::Path};

const LABELS: &str = include_str!("../../../fixtures/fmine-io/numtok_mda.tsv");

fn endpoint(value: Dec, step: Dec) -> String {
    assert_eq!(value.scale, step.scale);
    let mut label = format!("{}/{}", value.mantissa, step.mantissa);
    if value.scale != 0 {
        label.push_str(&format!("e-{}", value.scale));
    }
    label
}

fn score(actual: &[String], expected: &str, totals: &mut [usize; 3]) -> [usize; 3] {
    let labels: Vec<_> = expected.split_whitespace().filter(|&s| s != "-").collect();
    let hits = actual
        .iter()
        .filter(|s| labels.contains(&s.as_str()))
        .count();
    let counts = [hits, actual.len() - hits, labels.len() - hits];
    for (total, count) in totals.iter_mut().zip(counts) {
        *total += count;
    }
    counts
}

#[test]
#[ignore = "requires local MD&A sentences captured from the registered PDFs"]
fn first_reading_50_disclosure_sentences() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus_of_input_docs/labelled/lint_sentences.tsv");
    let corpus = fs::read_to_string(path).expect("local sentence capture");
    assert_eq!(
        sha256(corpus.as_bytes()).to_hex(),
        "317cfbbf6b63b576247537a25f19ef6d730a64c71cd5aac1d3a8228e433700d1"
    );
    let labels = LABELS.lines().filter(|l| !l.starts_with('#'));
    assert_eq!(corpus.lines().count(), 50);
    assert_eq!(labels.clone().count(), 50);
    let mut seen = BTreeSet::new();
    let (mut n, mut b, mut p) = ([0; 3], [0; 3], [0; 3]);
    for (row, line) in labels.zip(corpus.lines()) {
        let fields: Vec<_> = row.split('\t').collect();
        let [doc, page, _, _, hash, numbers, bases, periods] = fields[..] else {
            panic!("invalid label row");
        };
        let input: Vec<_> = line.split('\t').collect();
        assert_eq!(&input[..3], &[doc, page, hash]);
        let text = input[3];
        assert!(seen.insert(hash));
        assert_eq!(sha256(text.as_bytes()).to_hex(), hash);
        let (mut amounts, mut basis, mut period) = (Vec::new(), Vec::new(), Vec::new());
        let mut last = 0;
        for token in tokenize(text) {
            let (start, end) = token.span();
            assert!(last <= start && start < end && text.get(start..end).is_some());
            last = end;
            let span = format!("{start}-{end}=");
            match token {
                Token::Number(a) => {
                    assert!(a.raw == text[start..end]);
                    let mut label = span + &endpoint(a.value, a.step);
                    assert_eq!(a.range_with.is_some(), a.range_step.is_some());
                    if let Some((hi, step)) = a.range_with.zip(a.range_step) {
                        label.push_str("..");
                        label.push_str(&endpoint(hi, step));
                    }
                    if let Some(c) = a.currency {
                        label.push_str(&format!(":c{c:?}"));
                    }
                    if let Some(u) = a.unit {
                        label.push_str(&format!(":{u:?}"));
                    }
                    amounts.push(label);
                }
                Token::UnsupportedNumber { .. } => amounts.push(span + "unsupported"),
                Token::Basis { kind, .. } => basis.push(format!("{span}{kind:?}")),
                Token::Period { kind, .. } => {
                    let (key, year) = match kind {
                        PeriodTok::Quarter { q, year } => (format!("Q{q}"), year),
                        PeriodTok::Half { h, year } => (format!("H{h}"), year),
                        _ => (format!("{kind:?}"), None),
                    };
                    let year = year.map_or_else(|| "-".to_string(), |y| y.to_string());
                    period.push(format!("{span}{key}/{year}"));
                }
                Token::Unit { .. } => {}
            }
        }
        let [hits, extra, missed] = score(&amounts, numbers, &mut n);
        let [bt, bf, bm] = score(&basis, bases, &mut b);
        let [pt, pf, pm] = score(&period, periods, &mut p);
        println!(
            r#"{{"event":"lint_token_golden","doc":"{doc}","page":{page},"sentence_sha256":"{hash}","numbers_expected":{},"numbers_matched":{hits},"numbers_extra":{extra},"basis_tp":{bt},"basis_fp":{bf},"basis_fn":{bm},"period_tp":{pt},"period_fp":{pf},"period_fn":{pm}}}"#,
            hits + missed
        );
    }
    let [bt, bf, bm] = b;
    let [pt, pf, pm] = p;
    println!(
        r#"{{"event":"lint_token_golden_summary","readers":1,"sentences":50,"number_exact":{},"numbers_expected":{},"numbers_extra":{},"basis_precision":"{bt}/{}","basis_recall":"{bt}/{}","period_precision":"{pt}/{}","period_recall":"{pt}/{}"}}"#,
        n[0],
        n[0] + n[2],
        n[1],
        bt + bf,
        bt + bm,
        pt + pf,
        pt + pm
    );
    assert_eq!(n[1..], [0, 0], "unexpected or missed exact numbers");
    assert_eq!(b[1..], [0, 0], "unexpected or missed basis tokens");
    assert_eq!(p[1..], [0, 0], "unexpected or missed period tokens");
}
