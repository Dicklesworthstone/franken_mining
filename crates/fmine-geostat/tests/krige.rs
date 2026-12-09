//! `DeclaredOk` parity with GSLIB `kt3d` (`BD-238`, PO-STRATA-5): ordinary kriging of points and discretised
//! blocks, under nested rotated anisotropic models and searches, against `kt3d`'s answers in
//! `fixtures/fmine-geostat/kt3d_ok.txt` (capture record beside it).
//!
//! `kt3d`'s Gaussian covariance is exp(−(3h/a)²): this crate's Gaussian with every range divided by √3. The
//! fixture keeps `kt3d`'s ranges, and the test maps them.
//!
//! At every target the neighbourhood must be `kt3d`'s, sample for sample and in order, and a target `kt3d` left
//! unestimated must be unestimated with the same count. Estimates and kriging variances must agree within 10⁻⁶
//! relative (the variance's reference is floored at 10⁻⁶ of the total sill, for targets on a datum, where both
//! are zero to rounding). Weights must agree within 10⁻⁶ absolute (they sum to 1), and the Lagrange multiplier
//! within 10⁻⁶ of the total sill.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use fmine_claim::SpatialSupport;
use fmine_core::hash::sha256;
use fmine_geostat::Qty;
use fmine_geostat::krige::{BlockSupport, Kriged, OkParams, Search, ordinary};
use fmine_geostat::model::{Model, Ranges, Rotation, Shape, Structure};
use fmine_geostat::samples::{Sample, SampleSet};

const FIXTURE: &str = include_str!("../../../fixtures/fmine-geostat/kt3d_ok.txt");
const RECORD: &str = include_str!("../../../fixtures/fmine-geostat/kt3d_ok.txt.capture.toml");
const TOLERANCE: f64 = 1e-6;

/// `kt3d`'s answer at one target.
enum Answer {
    Unestimated(usize),
    Estimate {
        value: f64,
        variance: f64,
        lagrange: f64,
        used: Vec<(usize, f64)>,
    },
}

struct Case {
    name: String,
    nugget: f64,
    structures: Vec<Structure>,
    search: Search,
    support: BlockSupport,
    samples: Vec<Sample>,
    targets: Vec<([f64; 3], Answer)>,
}

fn num(s: &str) -> f64 {
    s.parse().unwrap()
}

fn rotation(f: &[&str]) -> Rotation {
    Rotation {
        azimuth_deg: Qty::new(num(f[0])),
        dip_deg: Qty::new(num(f[1])),
        rake_deg: Qty::new(num(f[2])),
    }
}

fn ranges(f: &[&str]) -> Ranges {
    Ranges {
        major_m: Qty::new(num(f[0])),
        semi_m: Qty::new(num(f[1])),
        minor_m: Qty::new(num(f[2])),
    }
}

fn cases() -> Vec<Case> {
    let mut out: Vec<Case> = Vec::new();
    for line in FIXTURE.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split(' ').collect();
        let case = out.last_mut();
        match f[0] {
            "case" => out.push(Case {
                name: f[1].to_string(),
                nugget: 0.0,
                structures: Vec::new(),
                search: Search {
                    radii: ranges(&["1", "1", "1"]),
                    rotation: Rotation::NONE,
                    min_samples: 0,
                    max_samples: 0,
                },
                support: BlockSupport::Point,
                samples: Vec::new(),
                targets: Vec::new(),
            }),
            "nugget" => case.unwrap().nugget = num(f[1]),
            "structure" => {
                let (shape, scale) = match f[1] {
                    "spherical" => (Shape::Spherical, 1.0),
                    "exponential" => (Shape::Exponential, 1.0),
                    "gaussian" => (Shape::Gaussian, 3.0_f64.sqrt()),
                    other => panic!("shape {other}"),
                };
                let r = ranges(&f[3..6]);
                case.unwrap().structures.push(Structure {
                    shape,
                    sill: Qty::new(num(f[2])),
                    ranges: Ranges {
                        major_m: Qty::new(r.major_m.value() / scale),
                        semi_m: Qty::new(r.semi_m.value() / scale),
                        minor_m: Qty::new(r.minor_m.value() / scale),
                    },
                    rotation: rotation(&f[6..9]),
                });
            }
            "search" => {
                case.unwrap().search = Search {
                    radii: ranges(&f[1..4]),
                    rotation: rotation(&f[4..7]),
                    min_samples: f[7].parse().unwrap(),
                    max_samples: f[8].parse().unwrap(),
                };
            }
            "block" => {
                let points: [u32; 3] = [
                    f[4].parse().unwrap(),
                    f[5].parse().unwrap(),
                    f[6].parse().unwrap(),
                ];
                case.unwrap().support = if points == [1, 1, 1] {
                    BlockSupport::Point
                } else {
                    BlockSupport::Block {
                        size_m: [
                            Qty::new(num(f[1])),
                            Qty::new(num(f[2])),
                            Qty::new(num(f[3])),
                        ],
                        points,
                    }
                };
            }
            "sample" => case.unwrap().samples.push(Sample {
                east_m: Qty::new(num(f[1])),
                north_m: Qty::new(num(f[2])),
                up_m: Qty::new(num(f[3])),
                value: Qty::new(num(f[4])),
                hole: 0,
            }),
            "target" => {
                let at = [num(f[1]), num(f[2]), num(f[3])];
                let na: usize = f[4].parse().unwrap();
                let answer = if f[5] == "unestimated" {
                    Answer::Unestimated(na)
                } else {
                    Answer::Estimate {
                        value: num(f[5]),
                        variance: num(f[6]),
                        lagrange: num(f[7]),
                        used: Vec::new(),
                    }
                };
                case.unwrap().targets.push((at, answer));
            }
            "used" => {
                let (_, answer) = case.unwrap().targets.last_mut().unwrap();
                let Answer::Estimate { used, .. } = answer else {
                    panic!("weights for an unestimated target");
                };
                used.push((f[1].parse().unwrap(), num(f[2])));
            }
            "end" => {}
            other => panic!("fixture line {other}"),
        }
    }
    out
}

/// |got − want| relative to |want|, or to `floor` where |want| is smaller.
fn relative(got: f64, want: f64, floor: f64) -> f64 {
    (got - want).abs() / want.abs().max(floor)
}

#[test]
fn test_the_fixture_is_the_recorded_capture() {
    let want = RECORD
        .lines()
        .find_map(|l| l.strip_prefix("outputs_digest = \"sha256:"))
        .and_then(|l| l.strip_suffix('"'))
        .unwrap();
    assert_eq!(sha256(FIXTURE.as_bytes()).to_hex(), want);
}

#[test]
fn test_declared_ok_reproduces_kt3d_ordinary_kriging() {
    let cases = cases();
    assert_eq!(cases.len(), 6);
    let (mut estimated, mut unestimated, mut worst) = (0, 0, [0.0_f64; 4]);
    for case in &cases {
        let model = Model::new(Qty::new(case.nugget), case.structures.clone()).unwrap();
        let sill = model.sill().value();
        let params = OkParams::new(model, case.search, case.support).unwrap();
        let samples = SampleSet::new(
            "EPSG:32735",
            SpatialSupport::PointCore,
            vec!["kt3d".to_string()],
            case.samples.clone(),
        )
        .unwrap();
        for (at, answer) in &case.targets {
            let got = ordinary(
                &params,
                &samples,
                [Qty::new(at[0]), Qty::new(at[1]), Qty::new(at[2])],
            )
            .unwrap();
            let what = format!("{} at {at:?}", case.name);
            match (answer, got) {
                (Answer::Unestimated(na), Kriged::Unestimated { found }) => {
                    assert_eq!(found, *na, "{what}");
                    unestimated += 1;
                }
                (
                    Answer::Estimate {
                        value,
                        variance,
                        lagrange,
                        used,
                    },
                    Kriged::Estimate {
                        value: v,
                        variance: s2,
                        lagrange: mu,
                        weights,
                    },
                ) => {
                    let ours: Vec<usize> = weights.iter().map(|w| w.sample).collect();
                    let theirs: Vec<usize> = used.iter().map(|u| u.0).collect();
                    assert_eq!(ours, theirs, "{what}: neighbourhood");
                    let errors = [
                        relative(v.value(), *value, 0.0),
                        relative(s2.value(), *variance, 1e-6 * sill),
                        weights
                            .iter()
                            .zip(used)
                            .map(|(w, u)| (w.weight.value() - u.1).abs())
                            .fold(0.0, f64::max),
                        (mu.value() - lagrange).abs() / sill,
                    ];
                    for (k, (e, label)) in errors
                        .iter()
                        .zip(["estimate", "variance", "weight", "lagrange"])
                        .enumerate()
                    {
                        assert!(*e <= TOLERANCE, "{what}: {label} off by {e:e}");
                        worst[k] = worst[k].max(*e);
                    }
                    estimated += 1;
                }
                (Answer::Unestimated(na), got) => {
                    panic!("{what}: kt3d left it unestimated ({na}), got {got:?}")
                }
                (Answer::Estimate { .. }, got) => panic!("{what}: kt3d estimated it, got {got:?}"),
            }
        }
    }
    assert_eq!((estimated, unestimated), (155, 17));
    eprintln!(
        "kt3d parity over {estimated} estimates, worst: estimate {:e}, variance {:e}, weight {:e}, lagrange {:e}",
        worst[0], worst[1], worst[2], worst[3]
    );
}
