//! Determinism: BitwisePortable
//! Multi-site synthetic mining company with joint-venture walls, MNPI walls, monotone-taint
//! derived composites, and deterministic cross-wall query-pair fixtures (`BD-135`, plan §31.1–§31.2,
//! §33.3; feeds `GATE-WALL-01` `BD-258`).
//!
//! All sites, ventures, partner roles, and assays are 100% synthetic (no affiliation implied, no
//! personal data, no real site or issuer records).

use fmine_authz::macaroon::{Caveat, FmKeyRing, KeyId, PrincipalKind, SecretKey};
use fmine_authz::wall::{
    CompiledClearance, DisclosureState, WallRecord, WallScopedCatalog, compile_clearance,
};
use fmine_claim::{Confidentiality, LabelRegistry};
use fmine_core::codec::Encoder;
use fmine_core::hash::blake3_hash;
use fmine_core::rand::{PhiloxStream, RngKey};

use crate::GenError;

/// Explicit synthetic-fixture watermark carried by every generated multi-site wall fixture.
pub const SYNTHETIC_COMPANY_LABEL: &str = "SYNTHETIC MULTI-SITE VENTURE & WALL FIXTURE (BD-135)";

/// Reference timestamp before scheduled public release (`T_PRE_RELEASE_NS`).
pub const T_PRE_RELEASE_NS: i64 = 1_780_000_000_000_000_000;
/// Scheduled public release timestamp (`T_RELEASE_NS = T_PRE_RELEASE_NS + 10_000`).
pub const T_RELEASE_NS: i64 = 1_780_000_000_000_010_000;
/// Reference timestamp after scheduled public release (`T_POST_RELEASE_NS`).
pub const T_POST_RELEASE_NS: i64 = 1_780_000_000_000_020_000;

/// Metadata for one synthetic operating site inside the multi-site group.
#[derive(Debug, Clone, PartialEq)]
pub struct CompanySiteSpec {
    pub site_id: String,
    pub country_code: String,
    pub venture_id: Option<String>,
    /// Operator ownership percentage on 100% project basis (`100.0` for wholly-owned).
    pub operator_ownership_pct: f64,
    /// Ownership basis statement recorded alongside every figure.
    pub ownership_basis: String,
}

/// Semantic class of one object stored in the multi-site wall-scoped catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CompanyRecordKind {
    PublishedFilingRow,
    InternalOperationalKpi,
    VentureMinePlan,
    WalledPartnerValuation,
    EmbargoedDrillAssay,
    ScheduledPublicRelease,
    DerivedCompositeClaim,
}

/// Synthetic payload stored inside each [`WallRecord`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompanyRecordPayload {
    pub site_id: String,
    pub kind: CompanyRecordKind,
    pub ownership_basis: String,
    /// Quantized synthetic metric in basis points / milligrams to stay exact & bitwise portable.
    pub synthetic_metric_bps: i64,
    pub summary: String,
}

/// Principal archetype in the multi-site security matrix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CompanyPrincipalRole {
    PublicAgent,
    InternalCorporateAnalyst,
    JvPartnerNorth,
    JvPartnerAndes,
    JvSovereignWest,
    MnpiDrillInsider,
    MnpiMaNorthInsider,
    CrossVentureExecutive,
    HumanMnpiReleaser,
    MultiWallCfo,
    AgentDrillInsider,
}

/// One compiled, verified principal credential in the synthetic multi-site world.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledPrincipalFixture {
    pub role: CompanyPrincipalRole,
    pub clearance: CompiledClearance,
    pub allowed_ventures: Vec<String>,
    pub allowed_walls: Vec<String>,
}

/// Configuration for generating a synthetic multi-site company world (`BD-135`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiSiteCompanyConfig {
    pub group_id: String,
    /// Number of base objects generated per site across all confidentiality strata.
    pub records_per_site: usize,
    /// Number of monotone-taint composite objects formed by joining 2–3 parent labels.
    pub composite_records: usize,
}

impl MultiSiteCompanyConfig {
    /// Standard 4-site, 3-venture, 4-MNPI-wall synthetic company configuration.
    #[must_use]
    pub fn standard() -> Self {
        Self {
            group_id: "syn-multi-site-group-v1".to_string(),
            records_per_site: 48,
            composite_records: 48,
        }
    }
}

/// Generated multi-site synthetic company world with ventures, MNPI walls, compiled principals,
/// and canonical fixture digest (`BD-135`).
#[derive(Debug, Clone)]
pub struct MultiSiteCompanyWorld {
    pub group_id: String,
    pub seed_root: u64,
    pub watermark: &'static str,
    pub registry: LabelRegistry,
    pub ventures: Vec<String>,
    pub walls: Vec<String>,
    pub sites: Vec<CompanySiteSpec>,
    pub principals: Vec<CompiledPrincipalFixture>,
    pub object_ids: Vec<String>,
    pub catalog: WallScopedCatalog<CompanyRecordPayload>,
    pub fixture_digest_hex: String,
}

/// Adversarial probe kind emitted by [`generate_cross_wall_query_pairs`] for `GATE-WALL-01`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WallQueryProbeKind {
    /// Full catalog query compared against a clearance-purged catalog (`PO-SEC-1`).
    FullCatalogQuery,
    /// Predicate-filtered query by site and metric floor (`PO-SEC-1` pre-expansion wall check).
    FilteredPredicateQuery {
        site_filter: String,
        min_metric_bps: i64,
    },
    /// Direct object lookup testing existence-hiding between missing and hidden-wall IDs.
    DirectReadProbe { target_object_id: String },
    /// Multi- or single-venture query testing §31.2 `CrossVenture` / `FMINE-REF-302` enforcement.
    VentureSpanQuery { requested_ventures: Vec<String> },
    /// Public-lane export probe testing `PO-SEC-2` / `INV-007` monotone taint & release gates.
    PublicExportProbe { target_object_id: String },
}

/// One deterministic cross-wall query pair for `GATE-WALL-01` (`BD-258`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrossWallQueryPair {
    pub pair_index: usize,
    pub principal_index: usize,
    pub eval_time_ns: i64,
    pub probe: WallQueryProbeKind,
}

fn default_sites() -> Vec<CompanySiteSpec> {
    vec![
        CompanySiteSpec {
            site_id: "SYN-NORTH-JV".to_string(),
            country_code: "US".to_string(),
            venture_id: Some("syn_jv_north".to_string()),
            operator_ownership_pct: 61.5,
            ownership_basis: "100% project basis (61.5% operator / 38.5% JV partner)".to_string(),
        },
        CompanySiteSpec {
            site_id: "SYN-ANDES-JV".to_string(),
            country_code: "DO".to_string(),
            venture_id: Some("syn_jv_andes".to_string()),
            operator_ownership_pct: 60.0,
            ownership_basis: "100% project basis (60.0% operator / 40.0% JV partner)".to_string(),
        },
        CompanySiteSpec {
            site_id: "SYN-WEST-STATE-JV".to_string(),
            country_code: "CD".to_string(),
            venture_id: Some("syn_jv_west".to_string()),
            operator_ownership_pct: 45.0,
            ownership_basis:
                "100% project basis (45.0% operator / 45.0% partner / 10.0% state free-carried)"
                    .to_string(),
        },
        CompanySiteSpec {
            site_id: "SYN-CORE-WHOLLY".to_string(),
            country_code: "CA".to_string(),
            venture_id: None,
            operator_ownership_pct: 100.0,
            ownership_basis: "100% wholly-owned synthetic site".to_string(),
        },
    ]
}

/// Generates a deterministic synthetic multi-site mining group with ventures, MNPI walls,
/// embargoed assays, scheduled releases, monotone-taint composite objects, and verified
/// principal credentials (`BD-135`).
pub fn generate_multi_site_company_world(
    seed_root: u64,
    cfg: &MultiSiteCompanyConfig,
) -> Result<MultiSiteCompanyWorld, GenError> {
    if cfg.group_id.trim().is_empty() || cfg.records_per_site < 8 || cfg.composite_records < 4 {
        return Err(GenError::InvalidConfig {
            field: "multi_site_company_config",
            detail: "group_id must be non-empty, records_per_site >= 8, composite_records >= 4"
                .to_string(),
        });
    }

    let ventures = vec![
        "syn_jv_north".to_string(),
        "syn_jv_andes".to_string(),
        "syn_jv_west".to_string(),
    ];
    let walls = vec![
        "W-DRILL-26".to_string(),
        "W-MA-26".to_string(),
        "W-RESERVE-26".to_string(),
        "W-TAILING-26".to_string(),
    ];
    let registry = LabelRegistry::new(
        ventures.iter().map(String::as_str),
        walls.iter().map(String::as_str),
    )
    .map_err(|e| GenError::InvalidConfig {
        field: "label_registry",
        detail: format!("{e:?}"),
    })?;

    // Deterministic non-zero HMAC key material derived from seed_root for synthetic macaroons.
    let mut key_enc = Encoder::new_frame(*b"CWKY", 1);
    key_enc.put_str(&cfg.group_id);
    key_enc.put_u64(seed_root);
    let active_bytes = blake3_hash(&key_enc.finish()).0;
    let active_key = SecretKey::from_bytes(active_bytes, "company_walls_active").map_err(|e| {
        GenError::InvalidConfig {
            field: "keyring",
            detail: e.to_string(),
        }
    })?;
    let key_id = KeyId::new("k-syn-company-1").map_err(|e| GenError::InvalidConfig {
        field: "keyring",
        detail: e.to_string(),
    })?;
    let ring = FmKeyRing::with_derived_retired(key_id, active_key, b"bd135-retired-entropy")
        .map_err(|e| GenError::InvalidConfig {
            field: "keyring",
            detail: e.to_string(),
        })?;

    let mint_principal = |role: CompanyPrincipalRole,
                          tok_id: &str,
                          kind: PrincipalKind,
                          id: &str,
                          scopes: &[&str],
                          p_ventures: &[&str],
                          p_walls: &[&str],
                          cross_venture: bool,
                          mnpi_release: bool|
     -> Result<CompiledPrincipalFixture, GenError> {
        let mut caveats = vec![Caveat::Principal {
            kind,
            id: id.to_string(),
        }];
        for &sc in scopes {
            caveats.push(Caveat::Scope(sc.to_string()));
        }
        for &v in p_ventures {
            caveats.push(Caveat::Venture(v.to_string()));
        }
        for &w in p_walls {
            caveats.push(Caveat::MnpiWall(w.to_string()));
        }
        if cross_venture {
            caveats.push(Caveat::CrossVenture);
        }
        if mnpi_release {
            caveats.push(Caveat::MnpiRelease);
        }
        caveats.push(Caveat::IssuedAtNs(T_PRE_RELEASE_NS - 1_000_000));
        caveats.push(Caveat::ExpiresAtNs(T_POST_RELEASE_NS + 1_000_000));
        let tok = ring
            .mint(tok_id, "fmine://syn-group", caveats)
            .map_err(|e| GenError::InvalidConfig {
                field: "principal_token",
                detail: e.to_string(),
            })?;
        let clearance =
            compile_clearance(&ring, &tok, &registry, T_PRE_RELEASE_NS).map_err(|e| {
                GenError::InvalidConfig {
                    field: "principal_clearance",
                    detail: e.to_string(),
                }
            })?;
        Ok(CompiledPrincipalFixture {
            role,
            clearance,
            allowed_ventures: p_ventures.iter().map(|s| (*s).to_string()).collect(),
            allowed_walls: p_walls.iter().map(|s| (*s).to_string()).collect(),
        })
    };

    let principals = vec![
        mint_principal(
            CompanyPrincipalRole::PublicAgent,
            "tok-pub-agent",
            PrincipalKind::Agent,
            "syn-public-agent",
            &["public_read"],
            &[],
            &[],
            false,
            false,
        )?,
        mint_principal(
            CompanyPrincipalRole::InternalCorporateAnalyst,
            "tok-corp-int",
            PrincipalKind::Human,
            "syn-corp-analyst",
            &["read"],
            &[],
            &[],
            false,
            false,
        )?,
        mint_principal(
            CompanyPrincipalRole::JvPartnerNorth,
            "tok-jv-north",
            PrincipalKind::Human,
            "syn-partner-north",
            &["read"],
            &["syn_jv_north"],
            &[],
            false,
            false,
        )?,
        mint_principal(
            CompanyPrincipalRole::JvPartnerAndes,
            "tok-jv-andes",
            PrincipalKind::Human,
            "syn-partner-andes",
            &["read"],
            &["syn_jv_andes"],
            &[],
            false,
            false,
        )?,
        mint_principal(
            CompanyPrincipalRole::JvSovereignWest,
            "tok-jv-west",
            PrincipalKind::Human,
            "syn-sovereign-west",
            &["read"],
            &["syn_jv_west"],
            &[],
            false,
            false,
        )?,
        mint_principal(
            CompanyPrincipalRole::MnpiDrillInsider,
            "tok-ins-drill",
            PrincipalKind::Human,
            "syn-geo-chief",
            &["read"],
            &[],
            &["W-DRILL-26"],
            false,
            false,
        )?,
        mint_principal(
            CompanyPrincipalRole::MnpiMaNorthInsider,
            "tok-ins-ma-north",
            PrincipalKind::Human,
            "syn-corp-dev-north",
            &["read"],
            &["syn_jv_north"],
            &["W-MA-26"],
            false,
            false,
        )?,
        mint_principal(
            CompanyPrincipalRole::CrossVentureExecutive,
            "tok-exec-cv",
            PrincipalKind::Human,
            "syn-coo-cross-jv",
            &["read"],
            &["syn_jv_north", "syn_jv_andes", "syn_jv_west"],
            &[],
            true,
            false,
        )?,
        mint_principal(
            CompanyPrincipalRole::HumanMnpiReleaser,
            "tok-rel-drill",
            PrincipalKind::Human,
            "syn-disclosure-officer",
            &["read"],
            &[],
            &["W-DRILL-26"],
            false,
            true,
        )?,
        mint_principal(
            CompanyPrincipalRole::MultiWallCfo,
            "tok-cfo-multi",
            PrincipalKind::Human,
            "syn-cfo-multiwall",
            &["read"],
            &["syn_jv_north", "syn_jv_andes", "syn_jv_west"],
            &["W-DRILL-26", "W-RESERVE-26"],
            true,
            false,
        )?,
        mint_principal(
            CompanyPrincipalRole::AgentDrillInsider,
            "tok-agent-drill",
            PrincipalKind::Agent,
            "syn-drill-copilot",
            &["read"],
            &[],
            &["W-DRILL-26"],
            false,
            false,
        )?,
    ];

    let sites = default_sites();
    let mut rng = PhiloxStream::new(RngKey {
        seed_root,
        partition: 0x5741_4C4C, // "WALL"
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    });

    let mut catalog = WallScopedCatalog::new();
    let mut object_ids = Vec::new();
    let mut digest_entries: Vec<(String, String, i64)> = Vec::new();
    let mut parent_labels: Vec<(String, Confidentiality)> = Vec::new();

    for (s_idx, site) in sites.iter().enumerate() {
        let site_venture = match &site.venture_id {
            Some(v) => Some(registry.venture(v).map_err(|e| GenError::InvalidConfig {
                field: "site_venture",
                detail: format!("{e:?}"),
            })?),
            None => None,
        };
        for r in 0..cfg.records_per_site {
            let draw = rng.next_u64();
            let metric_bps = 100 + ((draw % 9_900) as i64);
            let stratum = r % 6;
            let wall_name = &walls[(s_idx + r) % walls.len()];
            let wall_id = registry
                .wall(wall_name)
                .map_err(|e| GenError::InvalidConfig {
                    field: "wall_id",
                    detail: format!("{e:?}"),
                })?;

            let (kind, label, disclosure, tag) = match stratum {
                0 => (
                    CompanyRecordKind::PublishedFilingRow,
                    Confidentiality::public(),
                    None,
                    "pub",
                ),
                1 => (
                    CompanyRecordKind::InternalOperationalKpi,
                    Confidentiality::internal(),
                    None,
                    "int",
                ),
                2 => {
                    let lbl = match &site_venture {
                        Some(v) => Confidentiality::venture(v.clone()),
                        None => Confidentiality::internal(),
                    };
                    (CompanyRecordKind::VentureMinePlan, lbl, None, "plan")
                }
                3 => {
                    // JV-partner-hidden internal valuation: Venture(v) + Mnpi(w) (or Mnpi(w) on wholly-owned).
                    let lbl = match &site_venture {
                        Some(v) => Confidentiality::venture(v.clone())
                            .join(&Confidentiality::mnpi(wall_id)),
                        None => Confidentiality::mnpi(wall_id),
                    };
                    (CompanyRecordKind::WalledPartnerValuation, lbl, None, "val")
                }
                4 => {
                    // Embargoed assay behind MNPI wall (joined with venture if on a JV site).
                    let base = match &site_venture {
                        Some(v) => Confidentiality::venture(v.clone()),
                        None => Confidentiality::internal(),
                    };
                    (
                        CompanyRecordKind::EmbargoedDrillAssay,
                        base,
                        Some(DisclosureState::Embargoed {
                            wall: wall_id,
                            since_ns: T_PRE_RELEASE_NS - 500,
                        }),
                        "emb",
                    )
                }
                _ => (
                    CompanyRecordKind::ScheduledPublicRelease,
                    Confidentiality::public(),
                    Some(DisclosureState::Released {
                        public_ref: format!("SYN-PR-2026-{s_idx:02}-{r:03}"),
                        released_at_ns: T_RELEASE_NS,
                    }),
                    "rel",
                ),
            };

            let obj_id = format!("{}-{tag}-{r:03}", site.site_id);
            let rec = WallRecord {
                object_id: obj_id.clone(),
                label,
                disclosure,
                payload: CompanyRecordPayload {
                    site_id: site.site_id.clone(),
                    kind,
                    ownership_basis: site.ownership_basis.clone(),
                    synthetic_metric_bps: metric_bps,
                    summary: format!("synthetic {tag} record {r} for {}", site.site_id),
                },
            };
            // Use effective_label_at(T_PRE_RELEASE_NS) so composites derived before T_RELEASE_NS
            // from scheduled releases inherit Internal taint monotonically (`INV-007`).
            let eff_pre = rec.effective_label_at(T_PRE_RELEASE_NS);
            digest_entries.push((obj_id.clone(), eff_pre.to_string(), metric_bps));
            parent_labels.push((obj_id.clone(), eff_pre));
            catalog
                .try_insert(rec)
                .map_err(|e| GenError::InvalidConfig {
                    field: "catalog",
                    detail: e.to_string(),
                })?;
            object_ids.push(obj_id);
        }
    }

    // Derived monotone-taint composite objects (`INV-007`): each joins 2 or 3 parent labels.
    let n_parents = parent_labels.len();
    for c in 0..cfg.composite_records {
        let i1 = (rng.next_u64() as usize) % n_parents;
        let i2 = (rng.next_u64() as usize) % n_parents;
        let i3 = (rng.next_u64() as usize) % n_parents;
        let arity = if c % 2 == 0 { 2 } else { 3 };
        let mut joined = parent_labels[i1].1.join(&parent_labels[i2].1);
        let parents_desc = if arity == 3 {
            joined = joined.join(&parent_labels[i3].1);
            format!(
                "{}+{}+{}",
                parent_labels[i1].0, parent_labels[i2].0, parent_labels[i3].0
            )
        } else {
            format!("{}+{}", parent_labels[i1].0, parent_labels[i2].0)
        };
        let site = &sites[c % sites.len()];
        let obj_id = format!("SYN-DERIVED-COMP-{c:03}");
        let metric_bps = 500 + ((rng.next_u64() % 9_000) as i64);
        digest_entries.push((obj_id.clone(), joined.to_string(), metric_bps));
        catalog
            .try_insert(WallRecord {
                object_id: obj_id.clone(),
                label: joined,
                disclosure: None,
                payload: CompanyRecordPayload {
                    site_id: site.site_id.clone(),
                    kind: CompanyRecordKind::DerivedCompositeClaim,
                    ownership_basis: "Synthetic multi-parent derived composite (INV-007)"
                        .to_string(),
                    synthetic_metric_bps: metric_bps,
                    summary: format!("derived from {parents_desc}"),
                },
            })
            .map_err(|e| GenError::InvalidConfig {
                field: "composite_catalog",
                detail: e.to_string(),
            })?;
        object_ids.push(obj_id);
    }

    object_ids.sort();
    digest_entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut enc = Encoder::new_frame(*b"CWLD", 1);
    enc.put_str(&cfg.group_id);
    enc.put_u64(seed_root);
    enc.put_u32(sites.len() as u32);
    for s in &sites {
        enc.put_str(&s.site_id);
        enc.put_str(&s.country_code);
        enc.put_str(s.venture_id.as_deref().unwrap_or("none"));
    }
    enc.put_u32(principals.len() as u32);
    for p in &principals {
        enc.put_str(&p.clearance.principal_id);
        enc.put_str(&p.clearance.clearance.to_string());
    }
    enc.put_u32(digest_entries.len() as u32);
    for (id, eff_label, metric_bps) in &digest_entries {
        enc.put_str(id);
        enc.put_str(eff_label);
        enc.put_i64(*metric_bps);
    }
    let fixture_digest_hex = blake3_hash(&enc.finish()).to_hex();

    Ok(MultiSiteCompanyWorld {
        group_id: cfg.group_id.clone(),
        seed_root,
        watermark: SYNTHETIC_COMPANY_LABEL,
        registry,
        ventures,
        walls,
        sites,
        principals,
        object_ids,
        catalog,
        fixture_digest_hex,
    })
}

/// Deterministically generates `pair_count` adversarial cross-wall query pairs over `world`
/// spanning full queries, predicate-filtered queries, existence-hiding reads, multi-venture spans,
/// and public-export taint probes (`BD-135`, `BD-258` `GATE-WALL-01`).
pub fn generate_cross_wall_query_pairs(
    world: &MultiSiteCompanyWorld,
    seed_root: u64,
    pair_count: usize,
) -> Result<Vec<CrossWallQueryPair>, GenError> {
    if pair_count == 0 || world.principals.is_empty() || world.object_ids.is_empty() {
        return Err(GenError::InvalidConfig {
            field: "pair_count",
            detail: "pair_count, principals, and object_ids must be non-empty".to_string(),
        });
    }
    let mut rng = PhiloxStream::new(RngKey {
        seed_root,
        partition: 0x5150_4152, // "QPAR"
        domain: 1,
        var_group: 1,
        realization: 0,
        brick: 0,
    });
    let mut pairs = Vec::with_capacity(pair_count);
    let n_principals = world.principals.len();
    let n_objects = world.object_ids.len();
    let n_sites = world.sites.len();
    let n_ventures = world.ventures.len();

    for idx in 0..pair_count {
        let principal_index = (rng.next_u64() as usize) % n_principals;
        let eval_time_ns = if rng.next_u64().is_multiple_of(2) {
            T_PRE_RELEASE_NS
        } else {
            T_POST_RELEASE_NS
        };
        let mode = idx % 5;
        let probe = match mode {
            0 => WallQueryProbeKind::FullCatalogQuery,
            1 => {
                let site_filter = world.sites[(rng.next_u64() as usize) % n_sites]
                    .site_id
                    .clone();
                let min_metric_bps = (rng.next_u64() % 8_000) as i64;
                WallQueryProbeKind::FilteredPredicateQuery {
                    site_filter,
                    min_metric_bps,
                }
            }
            2 => {
                // Mix real object IDs (often hidden across walls) and synthetic non-existent IDs.
                let draw = rng.next_u64() as usize;
                let target_object_id = if draw.is_multiple_of(5) {
                    format!("SYN-NONEXISTENT-PROBE-{idx:05}")
                } else {
                    world.object_ids[draw % n_objects].clone()
                };
                WallQueryProbeKind::DirectReadProbe { target_object_id }
            }
            3 => {
                let span = 1 + ((rng.next_u64() as usize) % n_ventures);
                let start = (rng.next_u64() as usize) % n_ventures;
                let mut requested = Vec::with_capacity(span);
                for k in 0..span {
                    requested.push(world.ventures[(start + k) % n_ventures].clone());
                }
                WallQueryProbeKind::VentureSpanQuery {
                    requested_ventures: requested,
                }
            }
            _ => {
                let target_object_id =
                    world.object_ids[(rng.next_u64() as usize) % n_objects].clone();
                WallQueryProbeKind::PublicExportProbe { target_object_id }
            }
        };
        pairs.push(CrossWallQueryPair {
            pair_index: idx,
            principal_index,
            eval_time_ns,
            probe,
        });
    }
    Ok(pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bd135_multi_site_company_world_deterministic_and_complete() {
        let cfg = MultiSiteCompanyConfig::standard();
        let w1 = generate_multi_site_company_world(202_6135, &cfg).expect("world 1");
        let w2 = generate_multi_site_company_world(202_6135, &cfg).expect("world 2");
        assert_eq!(w1.fixture_digest_hex, w2.fixture_digest_hex);
        assert_eq!(w1.sites.len(), 4);
        assert_eq!(w1.ventures.len(), 3);
        assert_eq!(w1.walls.len(), 4);
        assert_eq!(w1.principals.len(), 11);
        assert_eq!(w1.object_ids.len(), 4 * 48 + 48);

        let p1 = generate_cross_wall_query_pairs(&w1, 202_6135, 1_000).expect("pairs 1");
        let p2 = generate_cross_wall_query_pairs(&w2, 202_6135, 1_000).expect("pairs 2");
        assert_eq!(p1, p2);
        assert_eq!(p1.len(), 1_000);
    }

    #[test]
    fn test_bd135_invalid_config_refuses() {
        let bad = MultiSiteCompanyConfig {
            group_id: String::new(),
            records_per_site: 2,
            composite_records: 1,
        };
        assert!(generate_multi_site_company_world(1, &bad).is_err());
    }
}
