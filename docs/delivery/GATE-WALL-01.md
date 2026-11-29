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
    - `test_fresh_eyes_disclosure_monotonicity_subset_ventures_scope_and_log_canonicalization`

## Measured Gate Run (FACT)

- **Commands:**
  - `cargo clippy -p fmine-authz -p fmine-drill -p fmine-gen -p fmine-public --all-targets -j 2 --locked -- -D warnings` (exit `0`)
  - `cargo test -p fmine-authz -p fmine-drill -j 1 --locked` (`fmine-authz`: `9 passed; 0 failed`; `fmine-drill`: `63 passed; 0 failed`)
  - `cargo test -p fmine-gen --lib company_walls -j 1 --locked` (`2 passed; 0 failed`)
  - `cargo test -p fmine-verify --test gate_wall_01 -j 1 --locked -- --nocapture` (`1 passed; 0 failed`, `7.54s`)
  - `cargo check --locked --manifest-path fuzz/Cargo.toml --all-targets -j 1` (exit `0`)
  - `cargo run -p xtask -j 1 --locked -- check-all` (exit `0`)
- **Host / Target:** RCH remote workers (`x86_64-unknown-linux-gnu`: `hz4`, `vmi1264463`, `vmi1227854`, `ovh-a`, `vmi1167313`), `dev` profile, `rustc 1.100` (`nightly-2026-08-31`)
- **Seed root:** `2026258` (`BitwisePortable` `Philox4x32-10`)
- **Multi-site fixture BLAKE3 digest:** `88ddf99e3d1486f56f071394d6f8ea233629e891c087a629fba717a64d1bbfe7` (binds every record's `object_id`, pre-release effective `Confidentiality` label, and `synthetic_metric_bps` as of commit `403eeefc`)
- **Aggregate `GATE-WALL-01` BLAKE3 digest:** `deb0a86b7f9b8191126971b8731395438fc962d43e13ea41ba35990f2f81208c`

| Probe / Invariant | Count | Observed Result | Threshold | Verdict |
|---|---:|---|---|---|
| Total cross-wall query pairs (`BD-258`) | `10,000` | `0` cross-wall leaks (`4` synthetic sites, `3` ventures including state-equity JV, `4` MNPI walls, `240` records incl. `48` derived monotone-taint composites, `11` principals) | `0` leaks | PASS |
| `PO-SEC-1` Full catalog differential (`FullCatalogQuery`) | `2,000` | Exact `(visible_count, items)` equality vs clearance-purged catalog (`0` mismatches) | `0` mismatches | PASS |
| `PO-SEC-1` Pre-expansion filtered query (`FilteredPredicateQuery`) | `2,000` | Exact equality vs purged catalog; `0` hidden-record predicate invocations | `0` hidden inspections | PASS |
| `PO-SEC-1` Existence-hiding direct read (`DirectReadProbe`) | `2,000` | Missing vs hidden-wall IDs yield identical `FMINE-REF-301` refusal; `0` hidden wall/venture names leaked | `0` leaks | PASS |
| §31.2 Multi-venture span guard (`VentureSpanQuery`) | `2,000` + subset isolation check | `1,545` unauthorized/non-`CrossVenture` spans refused with `FMINE-REF-302`; `455` authorized spans matched purged catalog identically; single-venture `CrossVenture` slice excluded all cross-venture composites (`0` leaks) | `0` bypasses | PASS |
| `PO-SEC-2` / `INV-007` Public export taint guard (`PublicExportProbe`) | `2,000` | `1,536` embargoed/pre-release/venture/tainted exports refused (`FMINE-REF-301`/`302`); `464` legally public or human-`MnpiRelease`-authorized exports admitted; `0` unauthorized escapes | `0` leaks | PASS |
| §31.1 Hash-chained insider-list `AccessLog` | `10,000` events | `verify_chain() == true`; per-wall `insider_principals_for_wall` contains only authorized insiders | Intact chain, zero unauthorized insiders | PASS |

## Validity Boundary

`GATE-WALL-01` exercises the in-memory `fmine-authz::wall::WallScopedCatalog` authorization kernel, first-party HMAC-SHA256 macaroon caveat compilation, monotone `Confidentiality` join-semilattice (`INV-007`), and hash-chained `AccessLog` on a synthetic multi-site company fixture (`SYNTHETIC MULTI-SITE VENTURE & WALL FIXTURE (BD-135)`). Physical deployment isolation (per-venture projection databases, network relays, penetration testing `GATE-SEC-01`, and durable ledger-backed `AccessEvent` persistence across restarts) belongs to downstream M2 security and operational beads (`BD-262`, `BD-348`); `BD-170` (`PO-CORE-5` assay embargo) and `BD-069` (public-lane separation and human no-access attestations) are implemented and verified separately.
