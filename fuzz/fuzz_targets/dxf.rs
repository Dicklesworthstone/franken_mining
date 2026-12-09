//! The ASCII DXF reader (`fmine_io::dxf`).
//!
//! Input: the bytes of a would-be DXF file. A document that is read must hold only finite coordinates, stay within
//! the vertex cap (3 a triangle, 2 a line, 1 a point or polyline vertex), read the same way twice, and become a
//! soup or a closed mesh or refuse, without a panic. Every refusal must map to a registered code.
#![no_main]

use fmine_crs::CrsId;
use fmine_io::dxf::{MAX_DXF_VERTICES, parse_ascii_dxf};
use libfuzzer_sys::fuzz_target;

fn finite(p: &[f64; 3]) -> bool {
    p.iter().all(|c| c.is_finite())
}

fuzz_target!(|data: &[u8]| {
    let doc = match parse_ascii_dxf(data, CrsId::REKO_DIQ_UTM41N) {
        Ok(doc) => doc,
        Err(e) => {
            let _ = e.to_refusal();
            return;
        }
    };
    assert!(doc.points.iter().all(|p| finite(&p.position)));
    assert!(doc.lines.iter().all(|l| finite(&l.start) && finite(&l.end)));
    assert!(doc.polylines.iter().flat_map(|p| &p.vertices).all(finite));
    assert!(doc.triangles.iter().flat_map(|t| &t.vertices).all(finite));
    let vertices = doc.points.len()
        + 2 * doc.lines.len()
        + doc
            .polylines
            .iter()
            .map(|p| p.vertices.len())
            .sum::<usize>()
        + 3 * doc.triangles.len();
    assert!(vertices <= MAX_DXF_VERTICES, "{vertices} vertices admitted");
    assert_eq!(
        parse_ascii_dxf(data, CrsId::REKO_DIQ_UTM41N).as_ref(),
        Ok(&doc)
    );
    if let Err(e) = doc.require_metres() {
        let _ = e.to_refusal();
    }
    match doc.to_triangle_soup(None) {
        Ok(soup) => assert_eq!(soup.triangles().len(), doc.triangles.len()),
        Err(e) => {
            let _ = e.to_refusal();
        }
    }
    match doc.certify_closed_mesh(None) {
        Ok(mesh) => {
            let v = mesh.volume();
            assert!(v.lo().value() <= v.hi().value());
        }
        Err(e) => {
            let _ = e.to_refusal();
        }
    }
});
