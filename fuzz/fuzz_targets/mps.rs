#![no_main]
//! Fuzz target for `fmine-lp::mps` free-format MPS LP reader, writer, and external `.sol` value
//! parser (`BD-197`, `bd-j2ay`, `bd-06kg`, `PO-PORT-1`).
//!
//! Input: first byte is selector; remaining bytes are decoded as UTF-8 text.
//! - `selector & 1 == 0`: runs `mps::read(text)`; on every admitted LP where `mps::write("FUZZ", ...)`
//!   succeeds, asserts exact canonical idempotence (`write -> read -> write == written`) and matching
//!   dimensions (`rows`, `cols`, `nnz`).
//! - `selector & 1 == 1`: splits on the first `NUL` (or uses a minimal LP) and fuzzes
//!   `mps::read_values` for both `Names::Columns` and `Names::Rows`.

use fmine_lp::mps::{self, Names};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&selector, rest)) = data.split_first() else {
        return;
    };
    if (selector & 1) == 0 {
        let Ok(text) = std::str::from_utf8(rest) else {
            return;
        };
        if let Ok(model) = mps::read(text)
            && let Ok(written) = mps::write("FUZZ", &model.problem)
        {
            let back =
                mps::read(&written).expect("mps::write output must parse back via mps::read");
            assert_eq!(model.problem.rows(), back.problem.rows());
            assert_eq!(model.problem.cols(), back.problem.cols());
            assert_eq!(model.problem.nnz(), back.problem.nnz());
            let written2 = mps::write("FUZZ", &back.problem)
                .expect("re-parsed MPS problem must write canonically");
            assert_eq!(
                written, written2,
                "MPS write -> read -> write must be byte-identical"
            );
        }
    } else {
        let (mps_bytes, sol_bytes) = match rest.iter().position(|&b| b == 0) {
            Some(pos) => (&rest[..pos], &rest[pos + 1..]),
            None => (
                b"NAME S\nROWS\n N OBJ\n L R0\nCOLUMNS\n C0 OBJ 1 R0 1\n C1 OBJ 2 R0 1\nRHS\n RHS R0 5\nENDATA\n"
                    .as_slice(),
                rest,
            ),
        };
        let (Ok(mps_text), Ok(sol_text)) = (
            std::str::from_utf8(mps_bytes),
            std::str::from_utf8(sol_bytes),
        ) else {
            return;
        };
        if let Ok(model) = mps::read(mps_text) {
            let _ = mps::read_values(sol_text, Names::Columns, &model.problem);
            let _ = mps::read_values(sol_text, Names::Rows, &model.problem);
        }
    }
});
