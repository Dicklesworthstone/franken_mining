#![no_main]
//! Fuzz target for all four `fmine-reserves` Hallmark `FMNE` binary formats (`CPAC`, `ESTM`, `QPDP`,
//! `RSLG`; `BD-169`, `BD-172`, `PO-PORT-1`).
//!
//! Input: selector byte selects format (`selector & 3`: 0 = `CPAC`, 1 = `ESTM`, 2 = `QPDP`,
//! 3 = `RSLG`) and framing (`selector & 4`: 0 = raw frame, 4 = wrapped with valid `FMNE` v1 CRC32C).

use fmine_core::codec::{MAGIC_FMNE, crc32c};
use fmine_reserves::ledger::{
    LEDGER_RECORD_TAG, LEDGER_RECORD_VERSION, decode_version, encode_version,
};
use fmine_reserves::register::{CompetentPersonAct, EstimateStatement};
use fmine_reserves::replay::{QP_DISPOSITION_TAG, QpIndexDisposition, REPLAY_FRAME_VERSION};
use libfuzzer_sys::fuzz_target;

fn wrap_frame(tag: [u8; 4], version: u16, body: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(14 + body.len());
    buf.extend_from_slice(&MAGIC_FMNE);
    buf.extend_from_slice(&tag);
    buf.extend_from_slice(&version.to_le_bytes());
    buf.extend_from_slice(body);
    let crc = crc32c(&buf);
    buf.extend_from_slice(&crc.to_le_bytes());
    buf
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, body)) = data.split_first() else {
        return;
    };
    let kind = selector & 3;
    let frame_it = (selector & 4) != 0;

    let buf;
    let bytes = if frame_it {
        let (tag, ver) = match kind {
            0 => (*b"CPAC", 1_u16),
            1 => (*b"ESTM", 1_u16),
            2 => (QP_DISPOSITION_TAG, REPLAY_FRAME_VERSION),
            _ => (LEDGER_RECORD_TAG, LEDGER_RECORD_VERSION),
        };
        buf = wrap_frame(tag, ver, body);
        &buf[..]
    } else {
        body
    };

    match kind {
        0 => {
            if let Ok(act) = CompetentPersonAct::decode_canonical(bytes) {
                let re = act.canonical_bytes().expect("decoded CPAC must re-encode");
                assert_eq!(re, bytes, "CPAC decode->encode must be canonical");
            }
        }
        1 => {
            if let Ok(est) = EstimateStatement::decode_canonical(bytes) {
                let re = est.canonical_bytes().expect("decoded ESTM must re-encode");
                assert_eq!(re, bytes, "ESTM decode->encode must be canonical");
            }
        }
        2 => {
            if let Ok(disp) = QpIndexDisposition::decode_canonical(bytes) {
                let re = disp.canonical_bytes().expect("decoded QPDP must re-encode");
                assert_eq!(re, bytes, "QPDP decode->encode must be canonical");
            }
        }
        _ => {
            if let Ok(ver) = decode_version(bytes) {
                let re = encode_version(&ver.record, ver.correction.as_deref())
                    .expect("decoded RSLG must re-encode");
                assert_eq!(re, bytes, "RSLG decode->encode must be canonical");
            }
        }
    }
});
