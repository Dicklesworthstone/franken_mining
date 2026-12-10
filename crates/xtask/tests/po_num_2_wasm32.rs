//! `PO-NUM-2` / `PO-BED-9` third-target witness: instantiate the compiled `wasm32-unknown-unknown`
//! module (`web/wasm/pkg/engine.wasm`, zero Wasm imports) and assert bit-for-bit equality against
//! native Rust for both `fmine_core::det::golden_digest_10k()` (10,000 evaluations across `exp`,
//! `ln`, `sin`, `cos`, `atan2`) and `fmine_core::rand` (`Philox4x32-10` reference vectors, 1,000
//! `PhiloxStream::next_normal()` draws, and 256 Owen-scrambled Sobol 2D points).

#![cfg(test)]
#![allow(clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use fmine_core::det;
use fmine_core::hash::blake3_hash;
use fmine_core::rand::{PhiloxStream, RngKey, philox4x32_10, sobol_owen_2d};

const PINNED_DET_10K: &str = "927a71067fdd069d69fbd77ae7d0de54f0fb1ddf10bde992638ffdf86faa1684";
const PINNED_PHILOX_WITNESS: &str =
    "817bcc16278b93bfd12b6a6bfd372570359834ab0b65bf00034553f12c244342";
const PINNED_DOWNSTREAM_10K: &str = concat!(
    "numerics_norm_cdf_inv_10k=c597baa370caa8d34160bf165d9dc13aa6c6fee3c50d44541d6a01c2ab6a993a\n",
    "numerics_cholesky_brent_10k=b7e9a3f30c520bfcb6cf55e7c8306348252ee2753ac53a5440cddf34c96c63f0\n",
    "calib_gaussian_crps_10k=d3a20c177f23259db387f4451373c8662dbd4d3178ec2b24e6b0e05d05b75f65\n",
    "calib_gaussian_log_score_10k=b59d447a25e88d6a669ac00492a8bb883be9a28ac4db057865be3cf659a8b1a8\n",
    "calib_rest_10k=9b06b492532266132b0df763ea0937e90f56bde07ef230789678c7a36134aedd\n",
    "metrics_log_mean_10k=bf89571e2deb3f4510a7d1184f812376fa81e899443f9b25e9aab6d183f3e490\n",
    "metrics_aisc_lmdi_10k=ae31929c9609d83a39953010f652a8dbb4a64bbb905f01c3552be834f92d8656\n",
);

fn native_downstream_10k_digests() -> String {
    let entries = [
        (
            "numerics_norm_cdf_inv_10k",
            fmine_numerics::golden_digest_norm_cdf_inv_10k(),
        ),
        (
            "numerics_cholesky_brent_10k",
            fmine_numerics::golden_digest_cholesky_brent_10k(),
        ),
        (
            "calib_gaussian_crps_10k",
            fmine_calib::golden_digest_gaussian_crps_10k(),
        ),
        (
            "calib_gaussian_log_score_10k",
            fmine_calib::golden_digest_gaussian_log_score_10k(),
        ),
        (
            "calib_rest_10k",
            fmine_calib::golden_digest_calib_rest_10k(),
        ),
        (
            "metrics_log_mean_10k",
            fmine_metrics::lmdi::golden_digest_logarithmic_mean_10k(),
        ),
        (
            "metrics_aisc_lmdi_10k",
            fmine_metrics::lmdi::golden_digest_decompose_aisc_lmdi_10k(),
        ),
    ];
    let mut text = String::with_capacity(entries.len() * 100);
    for (name, hex) in entries {
        text.push_str(name);
        text.push('=');
        text.push_str(&hex);
        text.push('\n');
    }
    text
}

fn native_philox_golden_digest() -> String {
    let mut bytes = Vec::with_capacity(3 * 16 + 1_000 * 8 + 256 * 16);
    let vectors: [([u32; 4], [u32; 2]); 3] = [
        ([0, 0, 0, 0], [0, 0]),
        ([0xffff_ffff; 4], [0xffff_ffff; 2]),
        (
            [0x243f_6a88, 0x85a3_08d3, 0x1319_8a2e, 0x0370_7344],
            [0xa409_3822, 0x299f_31d0],
        ),
    ];
    for (ctr, key) in vectors {
        for word in philox4x32_10(ctr, key) {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    }
    let mut stream = PhiloxStream::new(RngKey {
        seed_root: 0x464d_494e_4530_3031,
        partition: 1,
        domain: 2,
        var_group: 3,
        realization: 4,
        brick: 5,
    });
    for _ in 0..1_000 {
        bytes.extend_from_slice(&stream.next_normal().to_bits().to_le_bytes());
    }
    for i in 0..256u32 {
        let (u, v) = sobol_owen_2d(i, 42);
        bytes.extend_from_slice(&u.to_bits().to_le_bytes());
        bytes.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    blake3_hash(&bytes).to_hex()
}

fn find_js_runtime() -> &'static str {
    for candidate in ["node", "bun"] {
        if Command::new(candidate)
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return candidate;
        }
    }
    panic!("neither `node` nor `bun` is available in PATH to execute wasm32-unknown-unknown");
}

#[test]
fn test_po_num_2_native_det_10k_and_philox_pinned_digests() {
    assert_eq!(
        det::golden_digest_10k(),
        PINNED_DET_10K,
        "native det::golden_digest_10k diverged from pinned 3-ISA PO-NUM-2 digest"
    );
    assert_eq!(
        native_philox_golden_digest(),
        PINNED_PHILOX_WITNESS,
        "native Philox4x32-10 + Box-Muller + Sobol/Owen digest diverged from pinned 3-ISA digest"
    );
    assert_eq!(
        native_downstream_10k_digests(),
        PINNED_DOWNSTREAM_10K,
        "native downstream INT-NUM-001 10k digests diverged from pinned 3-ISA values"
    );
}

#[test]
#[ignore = "requires gitignored web/wasm/pkg/engine.wasm (`cd web && bun run wasm`) and node/bun; run with --ignored"]
fn test_po_num_2_wasm32_matches_native_det_10k_and_philox_bitwise() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf();
    let wasm_path = root.join("web/wasm/pkg/engine.wasm");
    assert!(
        wasm_path.is_file(),
        "compiled wasm32 module missing at {} (run `cd web && bun run wasm`)",
        wasm_path.display()
    );

    let script = r#"
const fs = require("node:fs");
const wasmPath = process.argv[1];
const bytes = fs.readFileSync(wasmPath);
const mod = new WebAssembly.Module(bytes);
const imports = WebAssembly.Module.imports(mod);
if (imports.length !== 0) {
  throw new Error("expected 0 Wasm imports, got " + JSON.stringify(imports));
}
const inst = new WebAssembly.Instance(mod, {});
const e = inst.exports;
const dec = new TextDecoder();
function readU8(status) {
  if (status !== 0) {
    const ptr = e.fm_err_ptr() >>> 0;
    const len = e.fm_err_len() >>> 0;
    throw new Error("wasm call refused: " + dec.decode(new Uint8Array(e.memory.buffer, ptr, len)));
  }
  const ptr = e.fm_out_u8_ptr() >>> 0;
  const len = e.fm_out_u8_len() >>> 0;
  return dec.decode(new Uint8Array(e.memory.buffer, ptr, len).slice());
}
const detHex = readU8(e.fm_det_golden_digest_10k());
const philoxHex = readU8(e.fm_philox_golden_digest());
const downstream = readU8(e.fm_po_num_2_downstream_digests());
process.stdout.write(detHex + "\n" + philoxHex + "\n" + downstream);
"#;

    let runtime = find_js_runtime();
    let output = Command::new(runtime)
        .arg("-e")
        .arg(script)
        .arg(&wasm_path)
        .output()
        .expect("run wasm32 PO-NUM-2 witness");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{runtime} failed to run {} (exit {:?}):\n--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}",
        wasm_path.display(),
        output.status.code()
    );

    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines.len(),
        9,
        "expected 9 digest lines (core det + philox + 7 downstream) from wasm32 witness, got:\n{stdout}"
    );
    let wasm_det = lines[0].trim();
    let wasm_philox = lines[1].trim();
    let wasm_downstream = format!("{}\n", lines[2..].join("\n"));

    let native_det = det::golden_digest_10k();
    assert_eq!(
        native_det, PINNED_DET_10K,
        "native det::golden_digest_10k diverged from pinned PO-NUM-2 digest"
    );
    assert_eq!(
        wasm_det, native_det,
        "PO-NUM-2 violation: wasm32 det::golden_digest_10k ({wasm_det}) != native ({native_det})"
    );

    let native_philox = native_philox_golden_digest();
    assert_eq!(
        wasm_philox, native_philox,
        "PO-NUM-2/PO-BED-9 violation: wasm32 philox witness ({wasm_philox}) != native ({native_philox})"
    );

    let native_downstream = native_downstream_10k_digests();
    assert_eq!(
        wasm_downstream, native_downstream,
        "PO-NUM-2 violation: wasm32 downstream 10k digests diverged from native:\n--- wasm32 ---\n{wasm_downstream}\n--- native ---\n{native_downstream}"
    );
}
