//! The LAS 1.4 reader (`fmine_io::las`).
//!
//! Input: the bytes of a would-be LAS file. A cloud that is read must have finite scales, offsets and box, as many
//! points as its header counts and no more than the cap, every point finite and inside the header's box widened by
//! twice the scale, as many VLRs and EVLRs as the header counts, and it must read the same way twice. Every refusal
//! must map to a registered code.
#![no_main]

use fmine_io::las::{MAX_LAS_POINTS, parse_las14};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let cloud = match parse_las14(data) {
        Ok(cloud) => cloud,
        Err(e) => {
            let _ = e.to_refusal();
            return;
        }
    };
    let h = &cloud.header;
    let header = [h.scale, h.offset, h.min_xyz, h.max_xyz];
    assert!(header.iter().flatten().all(|c| c.is_finite()));
    assert_eq!(cloud.points.len() as u64, h.point_count);
    assert!(cloud.points.len() <= MAX_LAS_POINTS);
    assert_eq!(
        cloud.vlrs.len() as u64,
        u64::from(h.num_vlrs) + u64::from(h.num_evlrs)
    );
    for p in &cloud.points {
        for (axis, c) in [p.x, p.y, p.z].into_iter().enumerate() {
            let slack = 2.0 * h.scale[axis] + 1e-9;
            assert!(c.is_finite(), "point coordinate {c}");
            assert!(h.min_xyz[axis] - slack <= c && c <= h.max_xyz[axis] + slack);
        }
    }
    assert_eq!(parse_las14(data).as_ref(), Ok(&cloud));
});
