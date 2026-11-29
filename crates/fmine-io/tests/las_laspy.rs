//! LAS parity with a pinned outside implementation (`BD-196`, GATE-PORT-01): laspy 2.7.0 wrote fifteen LAS files
//! and read each one back, and `fixtures/fmine-io/laspy_las.txt` holds both (capture record beside it). For every
//! LAS 1.4 file, in each point data record format 0 to 10, with WKT, Extra Bytes and an EVLR, `parse_las14` must
//! give laspy's header, VLRs and EVLRs, and every field of every point exactly: x, y and z bit for bit as
//! X * scale + offset. The scan angle is compared through the specification's units, whole degrees for formats 0
//! to 5 and 0.006 degrees for 6 to 10. The LAS 1.2 and 1.3 files must be refused by version, since the reader is
//! LAS 1.4's (plan §32.2).

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use fmine_core::hash::sha256;
use fmine_crs::CrsId;
use fmine_io::las::{LasError, LasPoint, parse_las14};

const FIXTURE: &str = include_str!("../../../fixtures/fmine-io/laspy_las.txt");
const RECORD: &str = include_str!("../../../fixtures/fmine-io/laspy_las.txt.capture.toml");

/// One LAS file of the fixture and laspy's reading of it.
struct Case {
    name: String,
    bytes: Vec<u8>,
    expect: String,
    facts: Vec<Vec<String>>,
}

fn unhex(text: &str) -> Vec<u8> {
    let digit = |c: u8| match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        _ => panic!("not a lower-case hex digit: {c}"),
    };
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    assert!(rest.is_empty(), "odd hex length");
    pairs
        .iter()
        .map(|&[h, l]| digit(h) << 4 | digit(l))
        .collect()
}

fn cases() -> Vec<Case> {
    let mut lines = FIXTURE.lines().filter(|l| !l.starts_with('#'));
    let mut out = Vec::new();
    while let Some(head) = lines.next() {
        let head: Vec<&str> = head.split(' ').collect();
        assert_eq!(
            head[0], "las",
            "expected a `las <name> <n>` line, got {head:?}"
        );
        let n: usize = head[2].parse().unwrap();
        let mut hex = String::new();
        while hex.len() < 2 * n {
            hex.push_str(lines.next().expect("hex line"));
        }
        let bytes = unhex(&hex);
        assert_eq!(bytes.len(), n, "{}", head[1]);
        assert_eq!(lines.next(), Some(format!("file {}", head[1]).as_str()));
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
            bytes,
            expect,
            facts,
        });
    }
    out
}

fn num<T: std::str::FromStr>(word: &str) -> T
where
    T::Err: std::fmt::Debug,
{
    word.parse().unwrap()
}

fn opt<T: std::str::FromStr>(word: &str) -> Option<T>
where
    T::Err: std::fmt::Debug,
{
    (word != "-").then(|| num(word))
}

fn xyz(words: &[String]) -> [f64; 3] {
    [num(&words[0]), num(&words[1]), num(&words[2])]
}

/// laspy's `p` line as the point fmine-io must decode.
fn point(format: u8, w: &[String]) -> LasPoint {
    let scan: i16 = num(&w[7]);
    LasPoint {
        x: num(&w[0]),
        y: num(&w[1]),
        z: num(&w[2]),
        intensity: num(&w[3]),
        return_number: num(&w[4]),
        number_of_returns: num(&w[5]),
        classification: num(&w[6]),
        scan_angle_deg: if format < 6 {
            f64::from(scan)
        } else {
            f64::from(scan) * 0.006
        },
        user_data: num(&w[8]),
        point_source_id: num(&w[9]),
        gps_time: opt(&w[10]),
        rgb: opt::<u16>(&w[11]).map(|r| [r, num(&w[12]), num(&w[13])]),
        nir: opt(&w[14]),
    }
}

#[test]
fn las_reader_matches_laspy_field_for_field_and_refuses_other_versions() {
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
    assert_eq!(cases.len(), 15);
    let (mut accepted, mut refused, mut points, mut vlrs, mut formats) = (0, 0, 0, 0, Vec::new());
    for case in &cases {
        let header = case
            .facts
            .iter()
            .find(|f| f[0] == "header")
            .expect("header");
        let parsed = parse_las14(&case.bytes);
        if case.expect == "refuse version" {
            assert_eq!(
                parsed.expect_err(&case.name),
                LasError::UnsupportedVersion {
                    major: num(&header[1]),
                    minor: num(&header[2]),
                },
                "{}",
                case.name
            );
            refused += 1;
            continue;
        }
        assert_eq!(case.expect, "ok");
        let cloud = parsed.unwrap_or_else(|e| panic!("{}: {e}", case.name));
        let h = &cloud.header;
        let format: u8 = num(&header[3]);
        let got = (
            (h.version_major, h.version_minor, h.point_format),
            (h.point_record_length, h.point_count, h.file_source_id),
            (h.global_encoding, h.num_vlrs, h.num_evlrs),
            (h.creation_day_of_year, h.creation_year),
        );
        let want = (
            (num(&header[1]), num(&header[2]), format),
            (num(&header[4]), num(&header[5]), num(&header[6])),
            (num(&header[7]), num(&header[8]), num(&header[9])),
            (num(&header[10]), num(&header[11])),
        );
        assert_eq!(got, want, "{} header", case.name);

        let mut want_vlrs = Vec::new();
        let mut want_points = Vec::new();
        for fact in &case.facts {
            match fact[0].as_str() {
                "header" => {}
                "names" => assert_eq!(
                    (
                        h.system_identifier.replace(' ', "_"),
                        h.generating_software.replace(' ', "_")
                    ),
                    (fact[1].clone(), fact[2].clone()),
                    "{}",
                    case.name
                ),
                "scale" => assert_eq!(h.scale, xyz(&fact[1..]), "{}", case.name),
                "offset" => assert_eq!(h.offset, xyz(&fact[1..]), "{}", case.name),
                "min" => assert_eq!(h.min_xyz, xyz(&fact[1..]), "{}", case.name),
                "max" => assert_eq!(h.max_xyz, xyz(&fact[1..]), "{}", case.name),
                "vlr" | "evlr" => want_vlrs.push((
                    fact[1].clone(),
                    num::<u16>(&fact[2]),
                    fact[3].clone(),
                    fact[4].clone(),
                    fact[0] == "evlr",
                )),
                "p" => want_points.push(point(format, &fact[1..])),
                other => panic!("{}: fact `{other}`", case.name),
            }
        }
        let got_vlrs: Vec<_> = cloud
            .vlrs
            .iter()
            .map(|v| {
                (
                    v.user_id.replace(' ', "_"),
                    v.record_id,
                    sha256(&v.payload).to_hex(),
                    if v.description.is_empty() {
                        "-".to_string()
                    } else {
                        v.description.replace(' ', "_")
                    },
                    v.is_extended,
                )
            })
            .collect();
        assert_eq!(got_vlrs, want_vlrs, "{} VLRs", case.name);
        let has_wkt = want_vlrs
            .iter()
            .any(|v| v.0 == "LASF_Projection" && v.1 == 2112);
        let utm41n = CrsId::Wgs84Utm {
            zone: 41,
            north: true,
        };
        assert_eq!(
            cloud.detected_crs,
            has_wkt.then_some(utm41n),
            "{} CRS",
            case.name
        );
        assert_eq!(cloud.points, want_points, "{} points", case.name);
        points += want_points.len();
        vlrs += want_vlrs.len();
        formats.push(format);
        accepted += 1;
    }
    formats.sort_unstable();
    formats.dedup();
    assert_eq!(formats, (0..=10).collect::<Vec<u8>>());
    assert_eq!((accepted, refused, points, vlrs), (13, 2, 296, 9));
}
