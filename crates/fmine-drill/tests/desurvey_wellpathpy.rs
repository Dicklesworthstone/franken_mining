//! Desurvey parity with a pinned outside implementation (`BD-238`, PO-CORE-1, GATE-STRATA-G1's desurvey clause):
//! wellpathpy 0.5.2's minimum-curvature positions, at every station and between stations on the arc, in
//! `fixtures/fmine-drill/wellpathpy_desurvey.txt` (capture record beside it).
//!
//! Seven holes from the collar: gentle 30 m legs, severe curvature on irregular legs from 3.5 m to 60 m (up to
//! 27.8° in one leg), an azimuth that crosses north, a near-vertical hole whose azimuth jumps at every station,
//! an up-hole, a turn within 2° of horizontal and a 2 km hole. At each of 991 depths, `Trace::at` must lie within
//! 1 mm per 1,000 m along the hole of wellpathpy's point, plus 10 nm for rounding at UTM-sized coordinates.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use fmine_core::hash::sha256;
use fmine_drill::desurvey::desurvey;
use fmine_drill::records::{self, Orientation, Survey};
use fmine_units::Qty;

#[allow(dead_code)]
#[path = "common/fixtures.rs"]
mod fixtures;

const FIXTURE: &str = include_str!("../../../fixtures/fmine-drill/wellpathpy_desurvey.txt");
const RECORD: &str =
    include_str!("../../../fixtures/fmine-drill/wellpathpy_desurvey.txt.capture.toml");
const HOLE: &str = "H1";

/// PO-CORE-1's tolerance at `depth_m` along the hole, plus 10 nm for rounding at UTM-sized coordinates.
fn tolerance_m(depth_m: f64) -> f64 {
    1e-3 * depth_m / 1000.0 + 1e-8
}

struct Case {
    name: String,
    surveys: Vec<Survey>,
    /// Depth (mm) and wellpathpy's offset from the collar (east, north, up), m.
    points: Vec<(u64, [f64; 3])>,
}

fn num(s: &str) -> f64 {
    s.parse().unwrap()
}

fn cases() -> Vec<Case> {
    let mut out: Vec<Case> = Vec::new();
    for line in FIXTURE.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split(' ').collect();
        match f[0] {
            "case" => out.push(Case {
                name: f[1].to_string(),
                surveys: Vec::new(),
                points: Vec::new(),
            }),
            "station" => {
                let case = out.last_mut().unwrap();
                let id = format!("S{}", case.surveys.len());
                let mut s = fixtures::survey(&id, HOLE, f[1].parse().unwrap());
                s.orientation = Some(Orientation {
                    azimuth_deg: Qty::new(num(f[2])),
                    dip_deg: Qty::new(num(f[3])),
                    ..s.orientation.unwrap()
                });
                case.surveys.push(s);
            }
            "at" => out
                .last_mut()
                .unwrap()
                .points
                .push((f[1].parse().unwrap(), [num(f[2]), num(f[3]), num(f[4])])),
            "end" => {}
            other => panic!("fixture line {other}"),
        }
    }
    out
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
fn test_desurvey_reproduces_wellpathpy_minimum_curvature() {
    let cases = cases();
    assert_eq!(cases.len(), 7);
    let collar = fixtures::collar(HOLE);
    let (mut points, mut worst_m, mut worst_share) = (0, 0.0_f64, 0.0_f64);
    for case in &cases {
        let trace = desurvey(&collar, &case.surveys).expect(&case.name);
        let origin = trace.collar();
        for (depth_mm, want) in &case.points {
            let at = trace.at(*depth_mm);
            assert!(!at.extrapolated, "{} at {depth_mm} mm", case.name);
            let got = [
                at.point.easting_m.value() - origin.easting_m.value(),
                at.point.northing_m.value() - origin.northing_m.value(),
                at.point.elevation_m.value() - origin.elevation_m.value(),
            ];
            let err = got
                .iter()
                .zip(want)
                .map(|(g, w)| (g - w) * (g - w))
                .sum::<f64>()
                .sqrt();
            #[allow(clippy::cast_precision_loss)]
            let depth_m = *depth_mm as f64 / 1000.0;
            let tolerance = tolerance_m(depth_m);
            assert!(
                err <= tolerance,
                "{} at {depth_mm} mm: {err:e} m from wellpathpy, tolerance {tolerance:e} m",
                case.name
            );
            worst_m = worst_m.max(err);
            worst_share = worst_share.max(err / tolerance);
            points += 1;
        }
    }
    assert_eq!(points, 991);
    eprintln!(
        "wellpathpy parity over {points} depths: worst {worst_m:e} m, {worst_share:e} of the tolerance"
    );
}
