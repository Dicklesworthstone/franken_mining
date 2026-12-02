#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use fmine_authz::macaroon::{KeyId, SecretKey};
    use fmine_authz::wall::{AccessAction, AccessDecision, compile_clearance};
    use fmine_claim::LabelRegistry;

    fn test_ring() -> FmKeyRing {
        FmKeyRing::with_derived_retired(
            KeyId::new("k-pub-lane-1").expect("id"),
            SecretKey::from_bytes([0x55; 32], "active").expect("key"),
            b"bd-069-lane-separation",
        )
        .expect("ring")
    }

    #[test]
    fn test_bd069_verified_walled_human_author_succeeds_and_receipt_is_deterministic() {
        let ring = test_ring();
        let att = AuthorAccessAttestation::sign_no_access(
            &ring,
            "att-1",
            "walled-analyst-alice",
            "barrick",
            1_000,
            10_000,
        )
        .expect("sign");

        let roster = BTreeSet::new();
        let r1 = verify_public_lane_access(
            &ring,
            "barrick",
            &PublicLaneLifecycle::Open,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            std::slice::from_ref(&att),
            &roster,
            2_000,
        )
        .expect("verified");
        let r2 = verify_public_lane_access(
            &ring,
            "barrick",
            &PublicLaneLifecycle::Open,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            std::slice::from_ref(&att),
            &roster,
            2_000,
        )
        .expect("verified repeat");
        assert_eq!(r1, r2);
        assert_eq!(r1.verified_human_authors, vec!["walled-analyst-alice"]);

        // Strict build profile enforcement matches the compile-time feature flag.
        let strict = verify_public_lane_access(
            &ring,
            "barrick",
            &PublicLaneLifecycle::Open,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::strict(),
            &[att],
            &roster,
            2_000,
        );
        if PUBLIC_LANE_BUILD_PROFILE {
            assert_eq!(
                strict.expect("public-lane profile ok").build_profile,
                "public-lane"
            );
        } else {
            let err = strict.expect_err("standard profile refused under strict policy");
            assert_eq!((err.code, err.exit_code), ("FMINE-REF-301", 7));
        }
    }

    #[test]
    fn test_bd069_refuses_private_access_authors_agents_tampering_and_insider_roster_hits() {
        let ring = test_ring();
        let roster = BTreeSet::new();

        // 1. Author admitting any of the three R7-C136/R7-C137 private-access flags is refused!
        for (insider, data_agr, non_pub) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let mut att = AuthorAccessAttestation::sign_no_access(
                &ring,
                "att-priv",
                "bob-private",
                "barrick",
                1_000,
                10_000,
            )
            .expect("sign");
            att.on_insider_list = insider;
            att.party_to_data_agreement = data_agr;
            att.received_non_public_info = non_pub;
            // Re-sign honestly with the true flags so EffectDigest passes and private-access gate triggers!
            let digest = att.attestation_digest();
            att.token = ring
                .mint(
                    "att-priv-signed",
                    "fmine://public-lane/barrick",
                    vec![
                        Caveat::Principal {
                            kind: PrincipalKind::Human,
                            id: "bob-private".to_string(),
                        },
                        Caveat::Scope("public_read".to_string()),
                        Caveat::IssuedAtNs(1_000),
                        Caveat::ExpiresAtNs(10_000),
                        Caveat::EffectDigest(digest.0),
                    ],
                )
                .expect("mint");
            let err = verify_public_lane_access(
                &ring,
                "barrick",
                &PublicLaneLifecycle::Open,
                PublicLaneActivity::NewPublicAnalysis,
                PublicLanePolicy::standard(),
                &[att],
                &roster,
                2_000,
            )
            .expect_err("private-access author MUST be refused");
            assert_eq!((err.code, err.exit_code), ("FMINE-REF-301", 7));
        }

        // 2. AI agent cannot sign no-access attestation (§31.1 -> FMINE-REF-304, exit 7).
        let mut agent_att = AuthorAccessAttestation::sign_no_access(
            &ring,
            "att-agent",
            "agent-claude",
            "barrick",
            1_000,
            10_000,
        )
        .expect("sign");
        let agent_digest = agent_att.attestation_digest();
        agent_att.token = ring
            .mint(
                "tok-agent-att",
                "fmine://public-lane/barrick",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Agent,
                        id: "agent-claude".to_string(),
                    },
                    Caveat::Scope("public_read".to_string()),
                    Caveat::IssuedAtNs(1_000),
                    Caveat::ExpiresAtNs(10_000),
                    Caveat::EffectDigest(agent_digest.0),
                ],
            )
            .expect("mint");
        let err_agent = verify_public_lane_access(
            &ring,
            "barrick",
            &PublicLaneLifecycle::Open,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            &[agent_att],
            &roster,
            2_000,
        )
        .expect_err("AI agent cannot sign");
        assert_eq!((err_agent.code, err_agent.exit_code), ("FMINE-REF-304", 7));

        // 3. Author who lies on self-attestation (`on_insider_list = false`) is caught by the
        //    hash-chained AccessLog insider roster from BD-093!
        let reg = LabelRegistry::new(["ngm"], ["W-DRILL-26"]).expect("reg");
        let insider_tok = ring
            .mint(
                "tok-ins",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "stealth-insider".to_string(),
                    },
                    Caveat::MnpiWall("W-DRILL-26".to_string()),
                ],
            )
            .expect("mint");
        let ins_clear = compile_clearance(&ring, &insider_tok, &reg, 1_500).expect("compile");
        let mut access_log = AccessLog::new();
        access_log.record(
            1_500,
            &ins_clear,
            AccessAction::ReadObject,
            "hole-rd-99",
            vec!["W-DRILL-26".to_string()],
            Vec::new(),
            AccessDecision::Allowed,
        );
        let live_roster = insider_roster_from_access_log(&access_log, &["W-DRILL-26"])
            .expect("roster from access log");
        let false_clean = AuthorAccessAttestation::sign_no_access(
            &ring,
            "att-stealth",
            "stealth-insider",
            "barrick",
            1_000,
            10_000,
        )
        .expect("sign");
        let err_roster = verify_public_lane_access(
            &ring,
            "barrick",
            &PublicLaneLifecycle::Open,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            &[false_clean],
            &live_roster,
            2_000,
        )
        .expect_err("AccessLog insider MUST be refused");
        assert_eq!(
            (err_roster.code, err_roster.exit_code),
            ("FMINE-REF-301", 7)
        );

        // 4. Tampering attestation issuer after signing fails EffectDigest binding (FMINE-REF-505).
        let mut tampered = AuthorAccessAttestation::sign_no_access(
            &ring, "att-tamp", "alice", "newmont", 1_000, 10_000,
        )
        .expect("sign");
        tampered.issuer = "barrick".to_string();
        let err_tamp = verify_author_attestation(&ring, &tampered, "barrick", &roster, 2_000)
            .expect_err("tampered body refused");
        assert_eq!(err_tamp.code, "FMINE-REF-505");

        // 5. Author token carrying an MNPI wall caveat is refused (FMINE-REF-301).
        let mut wall_att = AuthorAccessAttestation::sign_no_access(
            &ring,
            "att-wall",
            "walled-leak",
            "barrick",
            1_000,
            10_000,
        )
        .expect("sign");
        wall_att.token = wall_att
            .token
            .attenuate(Caveat::MnpiWall("W-DRILL-26".to_string()))
            .expect("attenuate");
        let err_wall = verify_author_attestation(&ring, &wall_att, "barrick", &roster, 2_000)
            .expect_err("wall caveat refused");
        assert_eq!((err_wall.code, err_wall.exit_code), ("FMINE-REF-301", 7));
    }

    #[test]
    fn test_bd069_gate_data_01_default_retirement_and_g_hall_5_renderer_guard() {
        let ring = test_ring();
        let roster = BTreeSet::new();
        let root = Digest32([0xAB; 32]);

        // Default post-GATE-DATA-01 with no eligible human author is Retired.
        let retired = PublicLaneLifecycle::default_post_gate_data_01(5_000, root, false);
        assert!(matches!(retired, PublicLaneLifecycle::Retired { .. }));

        // Retired lane allows PublishedValueReproduction and PreRegisteredForecastScoring with no new author...
        verify_public_lane_access(
            &ring,
            "barrick",
            &retired,
            PublicLaneActivity::PublishedValueReproduction,
            PublicLanePolicy::standard(),
            &[],
            &roster,
            6_000,
        )
        .expect("reproduction allowed when retired");
        verify_public_lane_access(
            &ring,
            "barrick",
            &retired,
            PublicLaneActivity::PreRegisteredForecastScoring,
            PublicLanePolicy::standard(),
            &[],
            &roster,
            6_000,
        )
        .expect("forecast scoring allowed when retired");
        // ...but ALWAYS refuses NewPublicAnalysis even with a valid attestation!
        let att = AuthorAccessAttestation::sign_no_access(
            &ring, "att-post", "alice", "barrick", 1_000, 10_000,
        )
        .expect("sign");
        let err_retired = verify_public_lane_access(
            &ring,
            "barrick",
            &retired,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            std::slice::from_ref(&att),
            &roster,
            6_000,
        )
        .expect_err("retired lane refuses new analysis");
        assert_eq!(
            (err_retired.code, err_retired.exit_code),
            ("FMINE-REF-301", 7)
        );

        // FrozenAtGateData01 allows NewPublicAnalysis ONLY with verified post-freeze walled human author(s).
        let frozen = PublicLaneLifecycle::default_post_gate_data_01(5_000, root, true);
        assert!(matches!(
            frozen,
            PublicLaneLifecycle::FrozenAtGateData01 { .. }
        ));
        assert_eq!(
            verify_public_lane_access(
                &ring,
                "barrick",
                &frozen,
                PublicLaneActivity::NewPublicAnalysis,
                PublicLanePolicy::standard(),
                &[],
                &roster,
                6_000,
            )
            .expect_err("empty author set refused")
            .code,
            "FMINE-REF-304"
        );
        // Stale pre-GATE-DATA-01 attestation (attested_at_ns = 1_000 < frozen_at_ns = 5_000) is REFUSED!
        assert_eq!(
            verify_public_lane_access(
                &ring,
                "barrick",
                &frozen,
                PublicLaneActivity::NewPublicAnalysis,
                PublicLanePolicy::standard(),
                std::slice::from_ref(&att),
                &roster,
                6_000,
            )
            .expect_err("stale pre-GATE-DATA-01 attestation must be refused")
            .code,
            "FMINE-REF-301"
        );
        // Post-freeze re-attestation (attested_at_ns = 5_500 >= frozen_at_ns = 5_000) is admitted.
        let post_freeze_att = AuthorAccessAttestation::sign_no_access(
            &ring,
            "att-post-freeze",
            "alice",
            "barrick",
            5_500,
            10_000,
        )
        .expect("sign post-freeze");
        verify_public_lane_access(
            &ring,
            "barrick",
            &frozen,
            PublicLaneActivity::NewPublicAnalysis,
            PublicLanePolicy::standard(),
            &[post_freeze_att],
            &roster,
            6_000,
        )
        .expect("post-freeze walled human author admitted under FrozenAtGateData01");

        // Verify all_insider_principals_from_access_log captures every walled insider across any wall.
        let reg = LabelRegistry::new(["ngm"], ["W-NEW-99"]).expect("reg");
        let ins_tok = ring
            .mint(
                "tok-any-wall",
                "fmine://corp",
                vec![
                    Caveat::Principal {
                        kind: PrincipalKind::Human,
                        id: "hidden-wall-insider".to_string(),
                    },
                    Caveat::MnpiWall("W-NEW-99".to_string()),
                ],
            )
            .expect("mint");
        let ins_clear = compile_clearance(&ring, &ins_tok, &reg, 5_600).expect("compile");
        let mut any_log = AccessLog::new();
        any_log.record(
            5_600,
            &ins_clear,
            AccessAction::ReadObject,
            "obj-1",
            vec!["W-NEW-99".to_string()],
            Vec::new(),
            AccessDecision::Allowed,
        );
        let full_roster = all_insider_principals_from_access_log(&any_log).expect("full roster");
        assert!(full_roster.contains("hidden-wall-insider"));

        // G-HALL-5 public renderer guard.
        enforce_g_hall_5_public_renderer(&Confidentiality::public(), false).expect("public clean");
        assert_eq!(
            enforce_g_hall_5_public_renderer(&Confidentiality::internal(), false)
                .expect_err("internal refused")
                .code,
            "FMINE-REF-301"
        );
        assert_eq!(
            enforce_g_hall_5_public_renderer(&Confidentiality::public(), true)
                .expect_err("internal sensitivity block refused")
                .code,
            "FMINE-REF-301"
        );
    }
}
