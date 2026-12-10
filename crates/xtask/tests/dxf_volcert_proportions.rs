//! Cross-crate integration tests wiring `fmine-io::dxf` directly into
//! `fmine-geom::volcert::block_proportions` (`BD-195`, `PO-STRATA-8`, plan §13.9).
//!
//! Verifies:
//! 1. Metric (`$INSUNITS = 6`) ASCII DXF closed solids on named layers code a `BlockGrid` with
//!    exact sub-cell `inside` and `band` counts matching an independent coordinate oracle (both
//!    lattice-aligned zero-band and off-lattice bracketed solids) while ignoring unclosed distractor
//!    layers;
//! 2. Exact volume bracketing `Σ inside * v_sub <= V_exact <= Σ (inside + band) * v_sub`;
//! 3. Refusals: non-metric / unitless DXF (`FMINE-REF-107`), open non-closed DXF surface
//!    (`FMINE-REF-207`), and missing layer (`FMINE-REF-109`).

#![cfg(test)]
#![allow(clippy::expect_used)]

use fmine_crs::CrsId;
use fmine_geom::volcert::BlockGrid;
use fmine_io::dxf::{DxfError, DxfUnits, parse_ascii_dxf};

fn emit_3dface(out: &mut String, layer: &str, pts: [[f64; 3]; 4]) {
    out.push_str(&format!("0\n3DFACE\n8\n{layer}\n"));
    for (i, pt) in pts.iter().enumerate() {
        let g = i as u32;
        out.push_str(&format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n",
            10 + g,
            pt[0],
            20 + g,
            pt[1],
            30 + g,
            pt[2]
        ));
    }
}

fn build_box_dxf(
    insunits: Option<i32>,
    layer: &str,
    min: [f64; 3],
    max: [f64; 3],
    skip_top_face: bool,
    extra_open_layer: Option<&str>,
) -> String {
    let mut dxf = String::from("0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1032\n");
    if let Some(code) = insunits {
        dxf.push_str(&format!("9\n$INSUNITS\n70\n{code}\n"));
    }
    dxf.push_str("0\nENDSEC\n0\nSECTION\n2\nENTITIES\n");

    let [x0, y0, z0] = min;
    let [x1, y1, z1] = max;
    // Bottom (-Z)
    emit_3dface(
        &mut dxf,
        layer,
        [[x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [x1, y0, z0]],
    );
    // Top (+Z)
    if !skip_top_face {
        emit_3dface(
            &mut dxf,
            layer,
            [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
        );
    }
    // Front (-Y)
    emit_3dface(
        &mut dxf,
        layer,
        [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
    );
    // Back (+Y)
    emit_3dface(
        &mut dxf,
        layer,
        [[x1, y1, z0], [x0, y1, z0], [x0, y1, z1], [x1, y1, z1]],
    );
    // Left (-X)
    emit_3dface(
        &mut dxf,
        layer,
        [[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]],
    );
    // Right (+X)
    emit_3dface(
        &mut dxf,
        layer,
        [[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]],
    );

    if let Some(other) = extra_open_layer {
        // An unclosed triangle on another layer; filtering to `layer` must ignore it cleanly.
        emit_3dface(
            &mut dxf,
            other,
            [
                [0.0, 0.0, 50.0],
                [10.0, 0.0, 50.0],
                [5.0, 10.0, 50.0],
                [5.0, 10.0, 50.0],
            ],
        );
    }

    dxf.push_str("0\nENDSEC\n0\nEOF\n");
    dxf
}

fn oracle_box_subcell_counts(
    box_min: [f64; 3],
    box_max: [f64; 3],
    grid_origin: [f64; 3],
    block_size: [f64; 3],
    block: [u32; 3],
    depth: u8,
) -> (u32, u32) {
    let n = 1usize << depth;
    let mut inside = 0u32;
    let mut band = 0u32;
    for ix in 0..n {
        let sx0 = grid_origin[0] + (f64::from(block[0]) + (ix as f64) / (n as f64)) * block_size[0];
        let sx1 =
            grid_origin[0] + (f64::from(block[0]) + ((ix + 1) as f64) / (n as f64)) * block_size[0];
        for iy in 0..n {
            let sy0 =
                grid_origin[1] + (f64::from(block[1]) + (iy as f64) / (n as f64)) * block_size[1];
            let sy1 = grid_origin[1]
                + (f64::from(block[1]) + ((iy + 1) as f64) / (n as f64)) * block_size[1];
            for iz in 0..n {
                let sz0 = grid_origin[2]
                    + (f64::from(block[2]) + (iz as f64) / (n as f64)) * block_size[2];
                let sz1 = grid_origin[2]
                    + (f64::from(block[2]) + ((iz + 1) as f64) / (n as f64)) * block_size[2];
                let wholly_in = sx0 >= box_min[0]
                    && sx1 <= box_max[0]
                    && sy0 >= box_min[1]
                    && sy1 <= box_max[1]
                    && sz0 >= box_min[2]
                    && sz1 <= box_max[2];
                let open_overlap = sx1 > box_min[0]
                    && sx0 < box_max[0]
                    && sy1 > box_min[1]
                    && sy0 < box_max[1]
                    && sz1 > box_min[2]
                    && sz0 < box_max[2];
                if wholly_in {
                    inside += 1;
                } else if open_overlap {
                    band += 1;
                }
            }
        }
    }
    (inside, band)
}

#[test]
fn test_dxf_proportions_in_surface_matches_exact_subcell_oracle_aligned_and_off_lattice() {
    let origin = [0.0, 0.0, 0.0];
    let size = [5.0, 5.0, 5.0];
    let counts = [4, 4, 3];
    let grid = BlockGrid::new(origin, size, counts).expect("valid block grid");
    let depth = 2u8; // 4^3 = 64 sub-cells per block, each 1.25 m cube (1.953125 m^3)
    let sub_vol = (size[0] * size[1] * size[2]) / f64::from(1u32 << (3 * depth));

    // Case 1: lattice-aligned box [2.5, 17.5] x [0, 20] x [5, 15] -> exact 3,000 m^3, zero band.
    let aligned_min = [2.5, 0.0, 5.0];
    let aligned_max = [17.5, 20.0, 15.0];
    let dxf_aligned = build_box_dxf(
        Some(6),
        "ORE_SOLID",
        aligned_min,
        aligned_max,
        false,
        Some("TOPO"),
    );
    let doc = parse_ascii_dxf(dxf_aligned.as_bytes(), CrsId::NGM_UTM11N).expect("parse metric DXF");

    let mesh = doc
        .certify_closed_mesh(Some("ORE_SOLID"))
        .expect("certify closed mesh");
    let vol = mesh.volume();
    assert!(vol.lo().value() <= 3_000.0 && 3_000.0 <= vol.hi().value());

    let props = doc
        .proportions_in_surface(Some("ORE_SOLID"), &grid, depth)
        .expect("DXF proportions_in_surface");
    assert_eq!(props.cells_per_block(), 64);

    let mut total_inside = 0u64;
    let mut total_band = 0u64;
    for ix in 0..4 {
        for iy in 0..4 {
            for iz in 0..3 {
                let got = props.get([ix, iy, iz]);
                let (want_in, want_band) = oracle_box_subcell_counts(
                    aligned_min,
                    aligned_max,
                    origin,
                    size,
                    [ix, iy, iz],
                    depth,
                );
                assert_eq!(
                    (got.inside(), got.band()),
                    (want_in, want_band),
                    "aligned block [{ix},{iy},{iz}] mismatch"
                );
                total_inside += u64::from(got.inside());
                total_band += u64::from(got.band());
            }
        }
    }
    assert_eq!(
        total_band, 0,
        "sub-cell-aligned DXF faces must produce zero band"
    );
    assert!(((total_inside as f64) * sub_vol - 3_000.0).abs() < 1e-12);

    // Case 2: off-lattice box [1.0, 14.0] x [1.0, 14.0] x [1.0, 11.0] -> exact 1,690 m^3.
    let off_min = [1.0, 1.0, 1.0];
    let off_max = [14.0, 14.0, 11.0];
    let dxf_off = build_box_dxf(Some(6), "ORE_SOLID", off_min, off_max, false, None);
    let doc_off =
        parse_ascii_dxf(dxf_off.as_bytes(), CrsId::NGM_UTM11N).expect("parse off-lattice DXF");
    let props_off = doc_off
        .proportions_in_surface(Some("ORE_SOLID"), &grid, depth)
        .expect("off-lattice DXF proportions_in_surface");

    let mut off_inside = 0u64;
    let mut off_band = 0u64;
    for ix in 0..4 {
        for iy in 0..4 {
            for iz in 0..3 {
                let got = props_off.get([ix, iy, iz]);
                let (want_in, want_band) =
                    oracle_box_subcell_counts(off_min, off_max, origin, size, [ix, iy, iz], depth);
                assert_eq!(
                    (got.inside(), got.band()),
                    (want_in, want_band),
                    "off-lattice block [{ix},{iy},{iz}] mismatch"
                );
                off_inside += u64::from(got.inside());
                off_band += u64::from(got.band());
            }
        }
    }
    let lo_vol = (off_inside as f64) * sub_vol;
    let hi_vol = ((off_inside + off_band) as f64) * sub_vol;
    assert!(
        off_band > 0,
        "off-lattice solid must have nonzero boundary band"
    );
    assert!(
        lo_vol <= 1_690.0 && 1_690.0 <= hi_vol,
        "exact volume 1690 m^3 not bracketed by [{lo_vol}, {hi_vol}]"
    );
}

#[test]
fn test_dxf_proportions_in_surface_refuses_non_metric_open_and_missing_layers() {
    let grid = BlockGrid::new([0.0, 0.0, 0.0], [5.0, 5.0, 5.0], [3, 3, 3]).expect("grid");

    // Feet DXF ($INSUNITS = 2) -> FMINE-REF-107 (never silently code a metric block model).
    let feet_dxf = build_box_dxf(
        Some(2),
        "ORE",
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 10.0],
        false,
        None,
    );
    let feet_doc = parse_ascii_dxf(feet_dxf.as_bytes(), CrsId::NGM_UTM11N).expect("parse");
    let err = feet_doc
        .proportions_in_surface(Some("ORE"), &grid, 1)
        .expect_err("feet DXF must refuse");
    assert_eq!(
        err,
        DxfError::UndeclaredOrNonMetricUnits {
            declared: Some(DxfUnits::Feet),
        }
    );
    assert_eq!(err.to_refusal().code, "FMINE-REF-107");

    // Unitless DXF ($INSUNITS = 0) -> FMINE-REF-107.
    let unitless_dxf = build_box_dxf(
        Some(0),
        "ORE",
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 10.0],
        false,
        None,
    );
    let unitless_doc = parse_ascii_dxf(unitless_dxf.as_bytes(), CrsId::NGM_UTM11N).expect("parse");
    assert_eq!(
        unitless_doc
            .proportions_in_surface(Some("ORE"), &grid, 1)
            .expect_err("unitless DXF must refuse")
            .to_refusal()
            .code,
        "FMINE-REF-107"
    );

    // Open surface (missing top face) -> FMINE-REF-207.
    let open_dxf = build_box_dxf(
        Some(6),
        "ORE",
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 10.0],
        true,
        None,
    );
    let open_doc = parse_ascii_dxf(open_dxf.as_bytes(), CrsId::NGM_UTM11N).expect("parse");
    let open_err = open_doc
        .proportions_in_surface(Some("ORE"), &grid, 1)
        .expect_err("open DXF must refuse");
    assert!(matches!(open_err, DxfError::GeometryRefusal(_)));
    assert_eq!(open_err.to_refusal().code, "FMINE-REF-207");

    // Missing layer -> FMINE-REF-109.
    let closed_dxf = build_box_dxf(
        Some(6),
        "ORE",
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 10.0],
        false,
        None,
    );
    let closed_doc = parse_ascii_dxf(closed_dxf.as_bytes(), CrsId::NGM_UTM11N).expect("parse");
    let empty_err = closed_doc
        .proportions_in_surface(Some("NO_SUCH_LAYER"), &grid, 1)
        .expect_err("missing layer must refuse");
    assert_eq!(empty_err, DxfError::EmptySurface);
    assert_eq!(empty_err.to_refusal().code, "FMINE-REF-109");
}
