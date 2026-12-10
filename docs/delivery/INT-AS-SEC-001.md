# INT-AS-SEC-001: `asupersync` Security & Durability Mitigations (B4 S3(a)–S3(d))

Verdict: **PASS FOR WORKSPACE MITIGATIONS S3(a)–S3(d) (solo-verified; standalone pure-Rust `fmine-authz` macaroon layer pending upstream `asupersync::security::MacaroonKeyRing` bridge)**

- **Beads:** `BD-092` (`bd-092`, commit `dbf453a`), `BD-073` (`bd-073`), `BD-110` (`bd-110`, commit `769b61c8`) · recorded in `docs/delivery/` under `bd-c36z.3` (`NB-19.3`)
- **Date recorded:** 2026-12-10
- **Plan specification:** §31.4 (`INT-AS-SEC-001`, `RISK-18`, Brenner B4 S3(a)–S3(d))
- **Claim type (§33.1):** `Known answers` (cryptographic/macaroon/plaintext/capability negative-control tests)

## Verified Mitigations (`FACT`)

| Clause | Defect Class (§31.4) | Enforcing Control & Verified Tests | Status |
|---|---|---|---|
| **S3(a)** | Region capability widening / uncontrolled `open_child_region` | `xtask check-caps` bans `open_child_region` and `ambient_root` outside `fmine-runtime` (`test_seeded_open_child_region_fails`, `test_seeded_ambient_root_fails_outside_the_runtime`); compile-time narrowing `compile_fail,E0277` doctests in `crates/fmine-runtime/src/region.rs`. | **PASS** |
| **S3(b)** | Zero-key retired macaroon / forged zero signature | `crates/fmine-authz/src/macaroon.rs` enforces non-zero retired key and unconditional zero-signature rejection: `test_hmac_sha256_rfc4231_known_answers`, `test_int_as_sec_001_b_random_retired_key_and_zero_signature_rejected`. | **PASS** |
| **S3(c)** | Unverified third-party macaroon caveats | `crates/fmine-authz/src/macaroon.rs` refuses third-party caveats at both mint and wire decode: `test_int_as_sec_001_c_third_party_caveat_refused_at_mint_and_decode`. | **PASS** |
| **S3(d)** | Plaintext ATP / unauthenticated sync transfer | `crates/fmine-sync` refuses plaintext transport frames (`FMINE-REF-505` exit `8`) and enforces authenticated chunk manifests. See [`INT-ATP-001.md`](./INT-ATP-001.md). | **PASS** |

## Honesty limits (`FACT`)

- Solo-verified; not independently reviewed by a second human.
- Per `crates/fmine-authz/CONTRACT.md` §10, `FmKeyRing` implements the pure-Rust HMAC-SHA256 first-party macaroon layer with the S3(b)/S3(c) mitigations directly; a direct bridge test wrapping `asupersync::security::MacaroonKeyRing` has not yet been wired.
