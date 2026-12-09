//! DXF parity with a pinned outside implementation (`BD-195`, GATE-PORT-01's "DXF entities exact", plan §32.2):
//! ezdxf 1.4.5 wrote nine DXF files and read each one back, and `fixtures/fmine-io/ezdxf_dxf.txt` holds both
//! (capture record beside it). For every file `parse_ascii_dxf` must give ezdxf's entities exactly, in WCS and in
//! file order, name in `skipped_entity_types` what ezdxf lists as skipped, report `$ACADVER` and `$INSUNITS` as
//! ezdxf does, and refuse by name the files whose `expect` line says so. 3DFACE quads and polyface faces are split
//! by the reader's rule, (v0, v1, v2) then (v0, v2, v3) unless v3 repeats v2 or v0.
//!
//! Volumes: the certified enclosure of each closed layer must hold the exact rational volume of ezdxf's faces
//! (computed with Python's fractions when the fixture was made) and be at most 1e-12 of it wide. ezdxf's own
//! `MeshDiagnose.volume` sums binary64 tetrahedra about the origin, which at UTM-sized coordinates is 0.2 m³ low on
//! the 43,650 m³ frustum (4.6e-6) and 1.3e-6 m³ low on the block; it is held to 1e-5 relative.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use std::collections::BTreeSet;

use fmine_core::hash::sha256;
use fmine_crs::CrsId;
use fmine_io::dxf::{
    DxfDocument, DxfError, DxfLine, DxfPoint, DxfPolyline, DxfTriangle, DxfUnits, parse_ascii_dxf,
};

const FIXTURE: &str = include_str!("../../../fixtures/fmine-io/ezdxf_dxf.txt");
const RECORD: &str = include_str!("../../../fixtures/fmine-io/ezdxf_dxf.txt.capture.toml");

/// One DXF file of the fixture and ezdxf's reading of it.
struct Case {
    name: String,
    dxf: String,
    version: String,
    units: Option<i32>,
    expect: String,
    facts: Vec<Vec<String>>,
}

fn cases() -> Vec<Case> {
    let mut lines = FIXTURE.lines().filter(|l| !l.starts_with('#'));
    let mut out = Vec::new();
    while let Some(head) = lines.next() {
        let head: Vec<&str> = head.split(' ').collect();
        assert_eq!(
            head[0], "dxf",
            "expected a `dxf <name> <n>` line, got {head:?}"
        );
        let n: usize = head[2].parse().unwrap();
        let mut dxf = String::new();
        for _ in 0..n {
            dxf.push_str(lines.next().expect("DXF line"));
            dxf.push('\n');
        }
        let file: Vec<String> = lines
            .next()
            .unwrap()
            .split(' ')
            .map(str::to_string)
            .collect();
        assert_eq!(
            (file[0].as_str(), file[1].as_str(), file[3].as_str()),
            ("file", head[1], "units")
        );
        let expect = lines
            .next()
            .unwrap()
            .strip_prefix("expect ")
            .unwrap()
            .to_string();
        let mut facts = Vec::new();
        for line in lines.by_ref() {
            if line == "end" {
                break;
            }
            facts.push(line.split(' ').map(str::to_string).collect());
        }
        out.push(Case {
            name: head[1].to_string(),
            dxf,
            version: file[2].clone(),
            units: (file[4] != "none").then(|| file[4].parse().unwrap()),
            expect,
            facts,
        });
    }
    out
}

fn floats(words: &[String]) -> Vec<f64> {
    words.iter().map(|w| w.parse().unwrap()).collect()
}

fn points(v: &[f64]) -> Vec<[f64; 3]> {
    let (whole, rest) = v.as_chunks::<3>();
    assert!(rest.is_empty(), "coordinates in threes");
    whole.to_vec()
}

/// The reader's split of a 3- or 4-cornered face into triangles.
fn split(layer: &str, corners: &[[f64; 3]], out: &mut Vec<DxfTriangle>) {
    let tri = |v: [[f64; 3]; 3]| DxfTriangle {
        layer: layer.to_string(),
        vertices: v,
    };
    out.push(tri([corners[0], corners[1], corners[2]]));
    if let Some(&d) = corners.get(3)
        && d != corners[2]
        && d != corners[0]
    {
        out.push(tri([corners[0], corners[2], d]));
    }
}

/// What the reader must return for a file it accepts, built from ezdxf's facts.
#[derive(Default)]
struct Expected {
    points: Vec<DxfPoint>,
    lines: Vec<DxfLine>,
    polylines: Vec<DxfPolyline>,
    triangles: Vec<DxfTriangle>,
    skipped: BTreeSet<String>,
    /// Layer, ezdxf's `MeshDiagnose.volume`, and the exact volume rounded to binary64.
    volumes: Vec<(String, f64, f64)>,
}

fn expected(case: &Case) -> Expected {
    let mut e = Expected::default();
    let mut faces_due = 0_usize;
    for fact in &case.facts {
        let layer = fact[1].clone();
        match fact[0].as_str() {
            "point" => e.points.push(DxfPoint {
                layer,
                position: points(&floats(&fact[2..]))[0],
            }),
            "line" => {
                let p = points(&floats(&fact[2..]));
                e.lines.push(DxfLine {
                    layer,
                    start: p[0],
                    end: p[1],
                });
            }
            "face" => split(&layer, &points(&floats(&fact[2..])), &mut e.triangles),
            "lwpolyline" | "polyline" => {
                let at = usize::from(fact[0] == "polyline");
                let layer = fact[1 + at].clone();
                let n: usize = fact[3 + at].parse().unwrap();
                let vertices = points(&floats(&fact[4 + at..]));
                assert_eq!(vertices.len(), n, "{}: {fact:?}", case.name);
                e.polylines.push(DxfPolyline {
                    layer,
                    closed: fact[2 + at] == "1",
                    vertices,
                });
            }
            "polyface" => faces_due = fact[2].parse().unwrap(),
            "pff" => {
                faces_due -= 1;
                split(&layer, &points(&floats(&fact[2..])), &mut e.triangles);
            }
            "polymesh" => {
                e.skipped.insert("POLYLINE (polygon mesh)".to_string());
            }
            "other" => {
                e.skipped.insert(fact[1].clone());
            }
            "paperspace" => {
                e.skipped.insert(format!("{} (paper space)", fact[1]));
            }
            // A mirrored 2D polyline; its WCS vertices are on its own fact line.
            "extrusion" => assert_eq!(fact[2..], ["0.0", "0.0", "-1.0"], "{}", case.name),
            "volume" => e.volumes.push((
                fact[1].clone(),
                fact[2].parse().unwrap(),
                fact[3].parse().unwrap(),
            )),
            other => panic!("{}: fact `{other}` in a file the reader accepts", case.name),
        }
    }
    assert_eq!(faces_due, 0, "{}: polyface face count", case.name);
    e
}

fn check_header(case: &Case, doc: &DxfDocument) {
    assert_eq!(
        doc.acad_version.as_deref(),
        Some(case.version.as_str()),
        "{}",
        case.name
    );
    assert_eq!(
        doc.insunits,
        case.units.map(DxfUnits::from_code),
        "{}",
        case.name
    );
    match doc.require_metres() {
        Ok(()) => assert_eq!(case.units, Some(6), "{}", case.name),
        Err(e) => assert_eq!(
            e,
            DxfError::UndeclaredOrNonMetricUnits {
                declared: doc.insunits
            }
        ),
    }
}

#[test]
fn dxf_reader_matches_ezdxf_entity_for_entity_and_refuses_by_name() {
    let digest = RECORD
        .lines()
        .find_map(|l| l.strip_prefix("outputs_digest = \"sha256:"))
        .and_then(|l| l.strip_suffix('"'))
        .expect("outputs_digest in the capture record");
    assert_eq!(
        sha256(FIXTURE.as_bytes()).to_hex(),
        digest,
        "fixture changed without a new record"
    );

    let cases = cases();
    assert_eq!(cases.len(), 9);
    let (mut accepted, mut refused, mut entities, mut volumes) = (0, 0, 0, 0);
    for case in &cases {
        let parsed = parse_ascii_dxf(case.dxf.as_bytes(), CrsId::REKO_DIQ_UTM41N);
        if let Some(reason) = case.expect.strip_prefix("refuse ") {
            let named = |kind: &str| {
                case.facts
                    .iter()
                    .find(|f| f[0] == kind)
                    .map(|f| f[1].clone())
                    .unwrap_or_else(|| panic!("{}: no `{kind}` fact", case.name))
            };
            let err = parsed.expect_err(&case.name);
            match (reason, &err) {
                ("bulge", DxfError::UnsupportedBulge { layer, .. })
                | ("extrusion", DxfError::UnsupportedExtrusion { layer, .. })
                | ("fit", DxfError::UnsupportedFitPolyline { layer, .. }) => {
                    assert_eq!(*layer, named(reason), "{}", case.name);
                }
                _ => panic!("{}: expected a {reason} refusal, got {err:?}", case.name),
            }
            refused += 1;
            continue;
        }
        assert_eq!(case.expect, "ok");
        let doc = parsed.unwrap_or_else(|e| panic!("{}: {e}", case.name));
        check_header(case, &doc);
        let want = expected(case);
        assert_eq!(doc.points, want.points, "{} points", case.name);
        assert_eq!(doc.lines, want.lines, "{} lines", case.name);
        assert_eq!(doc.polylines, want.polylines, "{} polylines", case.name);
        assert_eq!(doc.triangles, want.triangles, "{} triangles", case.name);
        assert_eq!(
            doc.skipped_entity_types, want.skipped,
            "{} skipped",
            case.name
        );
        for (layer, ezdxf, exact) in &want.volumes {
            let mesh = doc
                .certify_closed_mesh(Some(layer))
                .unwrap_or_else(|e| panic!("{} {layer}: {e}", case.name));
            let (lo, hi) = (mesh.volume().lo().value(), mesh.volume().hi().value());
            // lo and hi are binary64 values around the exact volume, so its nearest binary64 lies between them.
            assert!(
                lo <= *exact && *exact <= hi && hi - lo <= 1e-12 * exact,
                "{} {layer}: exact {exact} against [{lo}, {hi}]",
                case.name
            );
            assert!(
                (ezdxf - exact).abs() <= 1e-5 * exact,
                "{} {layer}: ezdxf {ezdxf}, exact {exact}",
                case.name
            );
            volumes += 1;
        }
        entities +=
            want.points.len() + want.lines.len() + want.polylines.len() + want.triangles.len();
        accepted += 1;
    }
    assert_eq!((accepted, refused, volumes), (4, 5, 2));
    assert_eq!(entities, 88, "entities compared");
}
