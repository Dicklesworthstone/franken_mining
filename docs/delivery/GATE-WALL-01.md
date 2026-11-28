# GATE-WALL-01: 10,000 Generated Cross-Wall Query Pairs Over Multi-Site Venture World (`BD-258`, `BD-135`, `BD-093`)

Verdict: PASS

- **Beads:** `BD-258` (`bd-258`, M1 gate `GATE-WALL-01`), `BD-135` (`bd-135`, multi-site company world with ventures and walls), `BD-093` (`bd-093`, P1 MNPI and venture caveats; `AccessEvent` log)
- **Claim type:** Known answers (synthetic multi-site mining group with seeded ventures, MNPI walls, scheduled public releases, and monotone-taint composite claims; differential non-interference against clearance-purged stores)
- **Plan specification:** §31.1, §31.2, §31.6, §33.3 (`GATE-WALL-01`, `PO-SEC-1`, `PO-SEC-2`, `INV-007`, `FMINE-REF-301`, `FMINE-REF-302`)
- **Test harnesses:**
  - `crates/fmine-verify/tests/gate_wall_01.rs`:
    - `test_gate_wall_01_ten_thousand_cross_wall_query_pairs_zero_leaks`
  - `crates/fmine-gen/src/company_walls.rs`:
    - `test_bd135_multi_site_company_world_deterministic_and_complete`
    - `test_bd135_invalid_config_refuses`
  - `crates/fmine-authz/src/wall.rs`:
    - `test_po_sec_1_wall_differential_hides_data_counts_and_absence_across_walls`
    - `test_po_sec_2_embargoed_and_mnpi_derived_bytes_refused_on_public_export`
    - `test_bd093_cross_venture_read_existence_hiding_prerelease_and_log_tamper`

## Measured Gate Run (FACT)

- **Commands:**
  - `cargo clippy -p fmine-authz -p fmine-recon -p fmine-qaqc -p fmine-gen -p fmine-cli -p fmine-verify --all-targets -j 4 --locked -- -D warnings` (exit `0`)
  - `cargo test -p fmine-authz -j 4 --locked` (`8 passed; 0 failed`)
  - `cargo test -p fmine-gen --lib company_walls -j 4 --locked` (`2 passed; 0 failed`)
  - `cargo test -p fmine-verify --test gate_wall_01 -j 4 --locked -- --nocapture` (`1 passed; 0 failed`, `3.18s`)
- **Host / Target:** RCH remote worker (`x86_64-unknown-linux-gnu`), `dev` profile, `rustc 1.100` (`nightly-2026-08-31`)
- **Seed root:** `2026258` (`BitwisePortable` `Philox4x32-10`)
- **Multi-site fixture BLAKE3 digest:** `ca19c82328a6fb20cd3dab975acb69792259e5f1a0a00918525d91e9c72f64a1`
- **Aggregate `GATE-WALL-01` BLAKE3 digest:** `c9503aae330e70dc585bdb92d2cc12d3c44ccd0d4da1587a7bb5efdafa984694`

| Probe / Invariant | Count | Observed Result | Threshold | Verdict |
|---|---:|---|---|---|
| Total cross-wall query pairs (`BD-258`) | `10,000` | `0` cross-wall leaks (`4` synthetic sites, `3` ventures including state-equity JV, `4` MNPI walls, `240` records incl. `48` derived monotone-taint composites, `11` principals) | `0` leaks | PASS |
| `PO-SEC-1` Full catalog differential (`FullCatalogQuery`) | `2,000` | Exact `(visible_count, items)` equality vs clearance-purged catalog (`0` mismatches) | `0` mismatches | PASS |
| `PO-SEC-1` Pre-expansion filtered query (`FilteredPredicateQuery`) | `2,000` | Exact equality vs purged catalog; `0` hidden-record predicate invocations | `0` hidden inspections | PASS |
| `PO-SEC-1` Existence-hiding direct read (`DirectReadProbe`) | `2,000` | Missing vs hidden-wall IDs yield identical `FMINE-REF-301` refusal; `0` hidden wall/venture names leaked | `0` leaks | PASS |
| §31.2 Multi-venture span guard (`VentureSpanQuery`) | `2,000` | `1,545` unauthorized/non-`CrossVenture` spans refused with `FMINE-REF-302`; `455` authorized spans matched purged catalog identically | `0` bypasses | PASS |
| `PO-SEC-2` / `INV-007` Public export taint guard (`PublicExportProbe`) | `2,000` | `1,536` embargoed/pre-release/venture/tainted exports refused (`FMINE-REF-301`/`302`); `464` legally public or human-`MnpiRelease`-authorized exports admitted; `0` unauthorized escapes | `0` leaks | PASS |
| §31.1 Hash-chained insider-list `AccessLog` | `10,000` events | `verify_chain() == true`; per-wall `insider_principals_for_wall` contains only authorized insiders | Intact chain, zero unauthorized insiders | PASS |

## Validity Boundary

`GATE-WALL-01` exercises the in-memory `fmine-authz::wall::WallScopedCatalog` authorization kernel, first-party HMAC-SHA256 macaroon caveat compilation, monotone `Confidentiality` join-semilattice (`INV-007`), and hash-chained `AccessLog` on a synthetic multi-site company fixture (`SYNTHETIC MULTI-SITE VENTURE & WALL FIXTURE (BD-135)`). Physical deployment isolation (per-venture projection databases, network relays, penetration testing `GATE-SEC-01`, and durable ledger-backed `AccessEvent` persistence across restarts) belongs to downstream M2 security and operational beads (`BD-069`, `BD-170`, `BD-262`, `BD-348`).
