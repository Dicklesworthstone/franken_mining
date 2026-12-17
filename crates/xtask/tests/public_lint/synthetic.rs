//! BD-345.S2/S5. Synthetic source workbooks and drafts only. Each mutation
//! has a paired clean draft. Expected outcomes never come from the checker.

use super::{KeyedCell, Verdict, lint_cited, observation, sentence};
use fmine_core::rand::{PhiloxStream, RngKey};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mutation {
    WrongDigit,
    Rounding,
    SwappedBasis,
    WrongPeriod,
    WrongOwnership,
    StaleClaim,
    Uncited,
    ProbabilityWithoutFlag,
    SwappedLink,
}

const CASES: [(Mutation, Verdict); 9] = [
    (Mutation::WrongDigit, Verdict::ValueMismatch),
    (Mutation::Rounding, Verdict::RoundingBeyondTolerance),
    (Mutation::SwappedBasis, Verdict::BasisMismatch),
    (Mutation::WrongPeriod, Verdict::PeriodMismatch),
    (Mutation::WrongOwnership, Verdict::BasisMismatch),
    (Mutation::StaleClaim, Verdict::Stale),
    (Mutation::Uncited, Verdict::Uncited),
    (
        Mutation::ProbabilityWithoutFlag,
        Verdict::UncalibratedProbability,
    ),
    (Mutation::SwappedLink, Verdict::BasisMismatch),
];

struct Pair {
    value: u64,
    // Same value, different subjects: swapping both links preserves every
    // digit and both link identities. Only semantic checking can catch it.
    claims: [KeyedCell; 2],
}

fn synthetic_pair(key: RngKey) -> Pair {
    let mut rng = PhiloxStream::new(key);
    // Leave room for a one-digit change with disjoint unit-width intervals.
    let value = 1000 + 10 * (rng.next_u64() % 900) + rng.next_u64() % 8;
    let raw = value.to_string();
    let claims = [
        observation(&raw, |_| {}),
        observation(&raw, |k| k.subject = "Site B".into()),
    ];
    Pair { value, claims }
}

#[derive(Clone, Copy)]
enum Format {
    Plain,
    Comma,
    Thin,
    Thousands,
}

impl Format {
    fn price(self, value: u64, extra_place: bool) -> String {
        let (whole, rest) = (value / 1000, value % 1000);
        let suffix = if extra_place { ".0" } else { "" };
        match self {
            Self::Plain => format!("${value}{suffix}/oz"),
            Self::Comma => format!("US${whole},{rest:03}{suffix}/oz"),
            Self::Thin => format!("US${whole}\u{202f}{rest:03}{suffix}/oz"),
            Self::Thousands => format!(
                "${whole}.{rest:03}{}k/oz",
                if extra_place { "0" } else { "" }
            ),
        }
    }
}

impl Pair {
    fn drafts(&self, format: Format, change: Option<Mutation>) -> [String; 2] {
        let [a, b] = &self.claims;
        let price = format.price(self.value, false);
        let first = sentence(a, &price);
        let second = sentence(b, &price);
        let (first, second) = match change {
            Some(Mutation::SwappedLink) => {
                let a_id = a.claim.claim_id.to_string();
                let b_id = b.claim.claim_id.to_string();
                (first.replace(&a_id, &b_id), second.replace(&b_id, &a_id))
            }
            Some(Mutation::WrongDigit) => {
                (sentence(a, &format.price(self.value + 2, false)), second)
            }
            Some(Mutation::Rounding) => (sentence(a, &format.price(self.value, true)), second),
            Some(Mutation::SwappedBasis) => (first.replace("ounce sold", "ounce produced"), second),
            Some(Mutation::WrongOwnership) => (
                first.replace("ownership basis unprinted", "100% basis"),
                second,
            ),
            Some(Mutation::WrongPeriod) => (first.replace("Q1 2030", "Q2 2030"), second),
            Some(Mutation::ProbabilityWithoutFlag) => {
                (first.replace("AISC", "probability of AISC"), second)
            }
            Some(Mutation::Uncited) => (
                first.replace(&format!("[{price}](fmine:{})", a.claim.claim_id), &price),
                second,
            ),
            // Staleness changes the source snapshot, never the cited text.
            None | Some(Mutation::StaleClaim) => (first, second),
        };
        [first, second]
    }
}

fn outcomes(lines: &[String; 2], claims: &[KeyedCell]) -> [Verdict; 2] {
    let check = |draft: &str| {
        let report = lint_cited(draft, claims);
        assert_eq!(report.findings.len(), 2, "{}", report.to_json());
        for f in &report.findings {
            assert_eq!(&draft[f.span.0..f.span.1], f.raw);
        }
        [report.findings[0].verdict, report.findings[1].verdict]
    };
    let [a, b] = lines;
    let normal = check(&format!("{a} {b}"));
    assert_eq!(check(&format!("{b} {a}")), [normal[1], normal[0]]);
    assert_eq!(
        check(&format!("Résumé. {a} Local notes follow. {b}")),
        normal
    );
    normal
}

#[test]
fn synthetic_mutations_by_class() {
    let mut total_false_verified = 0;
    for (class, expected) in CASES {
        let (mut hits, mut false_alarms, mut missed, mut false_verified) = (0, 0, 0, 0);
        for realization in 0..8 {
            let key = RngKey {
                seed_root: 345,
                partition: 5,
                domain: 0,
                var_group: 0,
                realization,
                brick: 0,
            };
            let pair = synthetic_pair(key);
            let replay = synthetic_pair(key);
            let mut changed = pair.claims.to_vec();
            if class == Mutation::StaleClaim {
                changed.push(observation(&pair.value.to_string(), |k| {
                    k.reporting_vintage.release = "2031Q1".into()
                }));
            }
            for format in [
                Format::Plain,
                Format::Comma,
                Format::Thin,
                Format::Thousands,
            ] {
                let clean = pair.drafts(format, None);
                let altered = pair.drafts(format, Some(class));
                assert_eq!(altered, replay.drafts(format, Some(class)));
                assert_eq!(altered == clean, class == Mutation::StaleClaim);
                let control = outcomes(&clean, &pair.claims);
                let result = outcomes(&altered, &changed);
                for i in 0..2 {
                    if i == 1 && class != Mutation::SwappedLink {
                        assert_eq!(
                            result[i],
                            Verdict::Verified,
                            "{class:?} disturbed the other assertion"
                        );
                        continue;
                    }
                    false_alarms += usize::from(control[i] == expected);
                    hits += usize::from(result[i] == expected);
                    missed += usize::from(result[i] != expected);
                    false_verified += usize::from(result[i] == Verdict::Verified);
                }
                assert_eq!(control, [Verdict::Verified; 2], "{clean:?}");
            }
        }
        // Count each edited assertion once. Reorderings and prose are
        // invariance checks, not more independent observations.
        let n = if class == Mutation::SwappedLink {
            64
        } else {
            32
        };
        println!(
            r#"{{"event":"lint_mutation","synthetic":true,"class":"{class:?}","expected":"{}","n":{n},"tp":{hits},"fp":{false_alarms},"fn":{missed},"precision":"{hits}/{}","recall":"{hits}/{}","false_verified":{false_verified}}}"#,
            expected.as_str(),
            hits + false_alarms,
            hits + missed
        );
        total_false_verified += false_verified;
        assert_eq!(
            (hits, false_alarms, missed, false_verified),
            (n, 0, 0, 0),
            "{class:?}"
        );
    }
    println!(
        r#"{{"event":"lint_mutation_summary","synthetic":true,"classes":{},"false_verified":{total_false_verified}}}"#,
        CASES.len()
    );
}
