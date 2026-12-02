#[cfg(test)]
mod tests {
    use super::*;
    use fmine_authz::human_token::{
        HumanAuthorityMintRequest, MAX_HUMAN_TOKEN_TTL_NS, mint_human_authority_token,
    };
    use fmine_authz::macaroon::{KeyId, SecretKey};

    fn q(n: i128, d: i128) -> ExactQty {
        ExactQty::new(n, d).unwrap()
    }

    fn base_lot() -> ConcentrateLotSpec {
        ConcentrateLotSpec {
            site_id: "barrick_lumwana".to_string(),
            lot_id: "CONC-2026-041".to_string(),
            product_kind: CustodyProductKind::CopperConcentrate,
            wet_mass_kg: ExactQty::from_integer(1_000_000),
            moisture: Some(MoistureDetermination {
                moisture_fraction: q(82, 1000),         // 8.2%
                upper_confidence_fraction: q(87, 1000), // 8.7% conservative upper bound
                measured_at_ns: 1_000_000_000_000,
                max_age_ns: 24 * 3_600 * 1_000_000_000, // 24 h
                certificate_id: "IMSBC-CERT-2026-041".to_string(),
            }),
            tml_fraction: Some(q(95, 1000)), // 9.5% TML
            evaluated_at_ns: 1_000_000_000_000 + 3_600 * 1_000_000_000, // 1 h old
        }
    }

    #[test]
    fn test_concentrate_moisture_tml_refusals_fmine_ref_403() {
        // 1. Valid concentrate lot below TML produces exact dry/water split & margin.
        let valid = prepare_concentrate_shipment(&base_lot()).unwrap();
        assert_eq!(valid.dry_mass_kg, ExactQty::from_integer(918_000));
        assert_eq!(valid.water_mass_kg, ExactQty::from_integer(82_000));
        assert_eq!(valid.safety_margin_below_tml, q(8, 1000)); // 9.5% - 8.7% = 0.8%

        // 2. Missing moisture determination -> FMINE-REF-403.
        let mut missing_m = base_lot();
        missing_m.moisture = None;
        assert_eq!(
            prepare_concentrate_shipment(&missing_m).unwrap_err().code,
            RefusalCode::UnknownMoistureVsTml403.spec().code
        );

        // 3. Missing TML -> FMINE-REF-403.
        let mut missing_tml = base_lot();
        missing_tml.tml_fraction = None;
        assert_eq!(
            prepare_concentrate_shipment(&missing_tml).unwrap_err().code,
            RefusalCode::UnknownMoistureVsTml403.spec().code
        );

        // 4. Stale moisture determination (> max_age_ns) -> FMINE-REF-403.
        let mut stale = base_lot();
        stale.evaluated_at_ns = 1_000_000_000_000 + 25 * 3_600 * 1_000_000_000;
        assert_eq!(
            prepare_concentrate_shipment(&stale).unwrap_err().code,
            RefusalCode::UnknownMoistureVsTml403.spec().code
        );

        // 5. Point moisture below TML, BUT upper confidence bound == TML -> FMINE-REF-403!
        let mut ucb_at_tml = base_lot();
        ucb_at_tml
            .moisture
            .as_mut()
            .unwrap()
            .upper_confidence_fraction = q(95, 1000);
        assert_eq!(
            prepare_concentrate_shipment(&ucb_at_tml).unwrap_err().code,
            RefusalCode::UnknownMoistureVsTml403.spec().code
        );

        // 6. Moisture above TML -> FMINE-REF-403.
        let mut above_tml = base_lot();
        above_tml.moisture.as_mut().unwrap().moisture_fraction = q(96, 1000);
        above_tml
            .moisture
            .as_mut()
            .unwrap()
            .upper_confidence_fraction = q(99, 1000);
        assert_eq!(
            prepare_concentrate_shipment(&above_tml).unwrap_err().code,
            RefusalCode::UnknownMoistureVsTml403.spec().code
        );
    }

    #[test]
    fn test_dore_vault_append_only_seal_log_and_refinery_outturn_discrepancy() {
        let mut vault = DoreVaultLog::new("barrick_kibali").unwrap();
        let bar1 = DoreBarInput {
            site_id: "barrick_kibali".to_string(),
            bar_id: "KIB-2026-B001".to_string(),
            seal_number: "SEAL-9001".to_string(),
            gross_mass_g: ExactQty::from_integer(25_000),
            top_pin_au_fraction: q(880, 1000),
            bottom_pin_au_fraction: q(882, 1000),
            ag_fraction: q(95, 1000),
            max_pin_spread_fraction: q(5, 1000),
        };
        let e1 = vault.append_bar(&bar1).unwrap();
        assert_eq!(e1.seq, 0);
        assert_eq!(e1.mean_au_fraction, q(881, 1000));
        assert_eq!(e1.contained_au_g, ExactQty::from_integer(22_025));
        assert_eq!(vault.total_au_g(), ExactQty::from_integer(22_025));

        // Duplicate seal number refused with FMINE-REF-507.
        let mut dup_seal = bar1.clone();
        dup_seal.bar_id = "KIB-2026-B002".to_string();
        assert_eq!(
            vault.append_bar(&dup_seal).unwrap_err().code,
            RefusalCode::FrozenRecordMutation507.spec().code
        );

        // Excessive top/bottom pin spread refused with FMINE-REF-109.
        let mut bad_spread = bar1;
        bad_spread.bar_id = "KIB-2026-B003".to_string();
        bad_spread.seal_number = "SEAL-9003".to_string();
        bad_spread.bottom_pin_au_fraction = q(895, 1000); // spread 1.5% > 0.5%
        assert_eq!(
            vault.append_bar(&bad_spread).unwrap_err().code,
            RefusalCode::OutsidePhysicalDomain109.spec().code
        );

        // Refinery outturn: within 15 bps passes cleanly; -35 bps opens restricted InvestigationCase.
        let ok_outturn = audit_refinery_outturn(
            "SHIP-001",
            ExactQty::from_integer(22_025),
            q(22_000, 1), // -25/22025 ≈ -11.35 bps <= 15 bps
            15,
        )
        .unwrap();
        assert!(!ok_outturn.investigation_case_required);
        assert!(!ok_outturn.restricted_visibility);

        let bad_outturn = audit_refinery_outturn(
            "SHIP-002",
            ExactQty::from_integer(22_025),
            q(21_940, 1), // -85/22025 ≈ -38.6 bps > 15 bps
            15,
        )
        .unwrap();
        assert!(bad_outturn.investigation_case_required);
        assert!(bad_outturn.restricted_visibility);
    }

    #[test]
    fn test_shipment_release_dual_attestation_tokens_and_staleness_guard() {
        let prepared = prepare_concentrate_shipment(&base_lot()).unwrap();
        let active_key = SecretKey::from_bytes([0x5A; 32], "active").unwrap();
        let retired_key = SecretKey::from_bytes([0xA5; 32], "retired").unwrap();
        let keyring = FmKeyRing::new(
            KeyId::new("k-site-active").unwrap(),
            active_key,
            KeyId::new("k-site-retired").unwrap(),
            retired_key,
        )
        .unwrap();
        let mut verifier = HumanTokenVerifier::new();

        let now_ns = 1_000_000_000_000 + 4_000 * 1_000_000_000; // within 24h moisture age
        let ttl = MAX_HUMAN_TOKEN_TTL_NS; // 15 min

        let tok_alice = mint_human_authority_token(
            &keyring,
            &HumanAuthorityMintRequest {
                token_id: "t-alice".to_string(),
                human_id: "qp.alice".to_string(),
                site: "barrick_lumwana".to_string(),
                effect_digest: prepared.effect_digest,
                issued_at_ns: now_ns - 10_000_000_000,
                ttl_ns: ttl,
                single_use_nonce: [0x11; 16],
            },
        )
        .unwrap();

        let tok_bob = mint_human_authority_token(
            &keyring,
            &HumanAuthorityMintRequest {
                token_id: "t-bob".to_string(),
                human_id: "met.bob".to_string(),
                site: "barrick_lumwana".to_string(),
                effect_digest: prepared.effect_digest,
                issued_at_ns: now_ns - 5_000_000_000,
                ttl_ns: ttl,
                single_use_nonce: [0x22; 16],
            },
        )
        .unwrap();

        // 1. Same human presenting two distinct tokens refused with FMINE-REF-304.
        let tok_alice_2 = mint_human_authority_token(
            &keyring,
            &HumanAuthorityMintRequest {
                token_id: "t-alice-2".to_string(),
                human_id: "qp.alice".to_string(),
                site: "barrick_lumwana".to_string(),
                effect_digest: prepared.effect_digest,
                issued_at_ns: now_ns - 5_000_000_000,
                ttl_ns: ttl,
                single_use_nonce: [0x33; 16],
            },
        )
        .unwrap();
        assert_eq!(
            release_shipment_with_dual_attestation(
                &prepared,
                &mut verifier,
                &keyring,
                &tok_alice,
                &tok_alice_2,
                now_ns,
            )
            .unwrap_err()
            .code,
            RefusalCode::MissingHumanToken304.spec().code
        );
        assert_eq!(verifier.consumed_count(), 0);

        // 2. Stale moisture at release time refuses with FMINE-REF-403 WITHOUT consuming tokens!
        let stale_now = prepared.moisture_measured_at_ns + prepared.moisture_max_age_ns + 1;
        assert_eq!(
            release_shipment_with_dual_attestation(
                &prepared,
                &mut verifier,
                &keyring,
                &tok_alice,
                &tok_bob,
                stale_now,
            )
            .unwrap_err()
            .code,
            RefusalCode::UnknownMoistureVsTml403.spec().code
        );
        assert_eq!(verifier.consumed_count(), 0);

        // 2b. Tampered PreparedShipmentRelease refuses with FMINE-REF-505 WITHOUT consuming tokens!
        let mut tampered_prepared = prepared.clone();
        tampered_prepared.wet_mass_kg = ExactQty::from_integer(2_000_000);
        assert_eq!(
            release_shipment_with_dual_attestation(
                &tampered_prepared,
                &mut verifier,
                &keyring,
                &tok_alice,
                &tok_bob,
                now_ns,
            )
            .unwrap_err()
            .code,
            RefusalCode::DigestMismatch505.spec().code
        );
        assert_eq!(verifier.consumed_count(), 0);

        // 2c. Re-signed PreparedShipmentRelease with violated mass conservation refuses with FMINE-REF-101 WITHOUT burning tokens!
        let mut bad_mass = prepared.clone();
        bad_mass.dry_mass_kg = ExactQty::from_integer(1);
        bad_mass.effect_digest = compute_prepared_effect_digest(&bad_mass).unwrap();
        assert_eq!(
            release_shipment_with_dual_attestation(
                &bad_mass,
                &mut verifier,
                &keyring,
                &tok_alice,
                &tok_bob,
                now_ns,
            )
            .unwrap_err()
            .code,
            RefusalCode::Conservation101.spec().code
        );
        assert_eq!(verifier.consumed_count(), 0);

        // Fresh-eyes regression: doré bar with zero Au pin assay or 100% Ag refuses with FMINE-REF-109.
        let mut vault = DoreVaultLog::new("barrick_lumwana").unwrap();
        assert_eq!(
            vault
                .append_bar(&DoreBarInput {
                    site_id: "barrick_lumwana".to_string(),
                    bar_id: "ZERO-AU".to_string(),
                    seal_number: "SEAL-ZERO".to_string(),
                    gross_mass_g: ExactQty::from_integer(10_000),
                    top_pin_au_fraction: ExactQty::from_integer(0),
                    bottom_pin_au_fraction: ExactQty::from_integer(0),
                    ag_fraction: q(50, 100),
                    max_pin_spread_fraction: q(5, 1000),
                })
                .unwrap_err()
                .code,
            RefusalCode::OutsidePhysicalDomain109.spec().code
        );

        // 3. Wrong effect digest refused with FMINE-REF-304.
        let mut wrong_digest = prepared.effect_digest;
        wrong_digest[0] ^= 0xFF;
        let tok_wrong_digest = mint_human_authority_token(
            &keyring,
            &HumanAuthorityMintRequest {
                token_id: "t-wrong".to_string(),
                human_id: "met.bob".to_string(),
                site: "barrick_lumwana".to_string(),
                effect_digest: wrong_digest,
                issued_at_ns: now_ns - 5_000_000_000,
                ttl_ns: ttl,
                single_use_nonce: [0x44; 16],
            },
        )
        .unwrap();
        assert_eq!(
            release_shipment_with_dual_attestation(
                &prepared,
                &mut verifier,
                &keyring,
                &tok_alice,
                &tok_wrong_digest,
                now_ns,
            )
            .unwrap_err()
            .code,
            RefusalCode::MissingHumanToken304.spec().code
        );

        // 4. Expired token (> 15 min) refused with FMINE-REF-304.
        let expired_now = now_ns + ttl + 1;
        assert_eq!(
            release_shipment_with_dual_attestation(
                &prepared,
                &mut verifier,
                &keyring,
                &tok_alice,
                &tok_bob,
                expired_now,
            )
            .unwrap_err()
            .code,
            RefusalCode::MissingHumanToken304.spec().code
        );

        // 5. Valid dual human attestation succeeds, sets execution_authorized = false, and consumes both nonces.
        let receipt = release_shipment_with_dual_attestation(
            &prepared,
            &mut verifier,
            &keyring,
            &tok_alice,
            &tok_bob,
            now_ns,
        )
        .unwrap();
        assert!(!receipt.execution_authorized);
        assert_eq!(receipt.dual_attestation.first.human_id, "qp.alice");
        assert_eq!(receipt.dual_attestation.second.human_id, "met.bob");
        assert_eq!(verifier.consumed_count(), 2);

        // 6. Replay of consumed tokens refused with FMINE-REF-304.
        assert_eq!(
            release_shipment_with_dual_attestation(
                &prepared,
                &mut verifier,
                &keyring,
                &tok_alice,
                &tok_bob,
                now_ns,
            )
            .unwrap_err()
            .code,
            RefusalCode::MissingHumanToken304.spec().code
        );
    }
}
