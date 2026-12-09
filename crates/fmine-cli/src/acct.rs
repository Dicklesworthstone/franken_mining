//! Bullion `franken_accounting` bridge verification slice (`fmine-fa-bridge`, `BD-9VSU` / `NB-12`).
//! Determinism: Exact
//!
//! Read-only & no-claim boundary (`INV-002`, `ADR-ERP-MIRROR-01`, §21.3): runs `check_a1` over the
//! workspace `posting_automaton.toml`, folds movements into `FMT-POST-1` Merkle-rooted batches
//! enforcing the `FA-ACC-04` (`<= 8,192 B` / `<= 128` rows) wire limit, checks `match_period` I2
//! accounting closure against SAP extract lines, and verifies `plan_trunk_post` I3 channel guards.
//! Performs zero subprocess calls and zero authority writes.

use std::collections::BTreeMap;
use std::path::Path;

use fmine_core::hash::sha256;
use fmine_evidence::{Refusal, RefusalCode};
use fmine_fa_bridge::automaton::{PostingAutomaton, check_a1};
use fmine_fa_bridge::erp_match::{
    MatchState, PostingLeg, ReviewedWorkpaper, SapLine, match_period,
};
use fmine_fa_bridge::merkle_fold::{
    DimensionTag, FoldGranularity, FoldSlotRequest, PostingSide, SourceLine, SourceMovement,
    decode_fmt_post_1, encode_fmt_post_1, fa_external_detail_wire_bytes, fold_slot,
    verify_folded_batch,
};
use fmine_fa_bridge::token::{SiteExtractProfile, derive_token};
use fmine_fa_bridge::trunk_guard::{TrunkChannel, TrunkPostIntent, plan_trunk_post};
use fmine_registry::books::{BookRow, BooksRegistry, LedgerOfRecord};
use fmine_registry::toml_subset::TomlDoc;

use crate::geotech::{
    SliceInput, default_next_actions, invalid_input, load_worksheet, parse_slice_args, row_opt_str,
    row_req_str, row_req_u64, top_opt_str, top_req_str, top_req_u64,
};
use crate::{Envelope, json_string as js};

pub(super) const VERB: &str = "acct check";
pub(super) const USAGE: &str = "acct check (--synthetic | --input <worksheet.toml>)";
pub(super) const SCHEMA: &str = "fmine.acct-check.v1";

const NO_CLAIM: &str = "Checks posting automaton A1 reachability, FMT-POST-1 Merkle batch folding, FA-ACC-04 wire limits, ERP I2 period matching, and trunk-guard channel rules in memory only. Never invokes franken_accounting or mutates any ledger (INV-002).";

pub(super) fn parse(words: &[String]) -> Result<SliceInput, String> {
    parse_slice_args(words, "acct", "check", USAGE)
}

fn match_state_str(s: MatchState) -> &'static str {
    match s {
        MatchState::Matched => "matched",
        MatchState::MatchedByAttestation => "matched_by_attestation",
        MatchState::AmountDiffers => "amount_differs",
        MatchState::Partial => "partial",
        MatchState::Duplicate => "duplicate",
        MatchState::Reversed => "reversed",
        MatchState::Unposted => "unposted",
        MatchState::ForeignToken => "foreign_token",
        MatchState::DocTypeWithoutToken => "doc_type_without_token",
        MatchState::TokenWithoutDocType => "token_without_doc_type",
    }
}

struct AcctInputs {
    book_id: String,
    site_id: String,
    company_code: String,
    period: String,
    effective_date: String,
    ledger_of_record: LedgerOfRecord,
    trunk_channel: TrunkChannel,
    granularity: FoldGranularity,
    currency: String,
    decimals: u8,
    movements: Vec<SourceMovement>,
    sap_delta_minor: i128,
}

fn synthetic_inputs() -> AcctInputs {
    let batch_digest = sha256(b"fmine-syn-acct-batch-2026-12");
    let movements = vec![
        SourceMovement {
            movement_id: "MOV-001".to_string(),
            cost_center: "CC-MINE".to_string(),
            product: "AU-DORE".to_string(),
            lines: vec![
                SourceLine {
                    ledger_batch_digest: batch_digest,
                    line_seq: 1,
                    account: "1410".to_string(),
                    side: PostingSide::Debit,
                    unit: "USD".to_string(),
                    amount_minor: 125_000_00,
                    dimensions: vec![DimensionTag {
                        kind_id: 1,
                        key: "site".to_string(),
                        value: "syn01".to_string(),
                    }],
                },
                SourceLine {
                    ledger_batch_digest: batch_digest,
                    line_seq: 2,
                    account: "5100".to_string(),
                    side: PostingSide::Credit,
                    unit: "USD".to_string(),
                    amount_minor: 125_000_00,
                    dimensions: vec![DimensionTag {
                        kind_id: 1,
                        key: "site".to_string(),
                        value: "syn01".to_string(),
                    }],
                },
            ],
        },
        SourceMovement {
            movement_id: "MOV-002".to_string(),
            cost_center: "CC-MILL".to_string(),
            product: "AU-DORE".to_string(),
            lines: vec![
                SourceLine {
                    ledger_batch_digest: batch_digest,
                    line_seq: 3,
                    account: "1410".to_string(),
                    side: PostingSide::Debit,
                    unit: "USD".to_string(),
                    amount_minor: 84_500_00,
                    dimensions: vec![DimensionTag {
                        kind_id: 1,
                        key: "site".to_string(),
                        value: "syn01".to_string(),
                    }],
                },
                SourceLine {
                    ledger_batch_digest: batch_digest,
                    line_seq: 4,
                    account: "5100".to_string(),
                    side: PostingSide::Credit,
                    unit: "USD".to_string(),
                    amount_minor: 84_500_00,
                    dimensions: vec![DimensionTag {
                        kind_id: 1,
                        key: "site".to_string(),
                        value: "syn01".to_string(),
                    }],
                },
            ],
        },
    ];
    AcctInputs {
        book_id: "syn-gold".to_string(),
        site_id: "syn01".to_string(),
        company_code: "1000".to_string(),
        period: "2026-P12".to_string(),
        effective_date: "2026-12-08".to_string(),
        ledger_of_record: LedgerOfRecord::Fa,
        trunk_channel: TrunkChannel::BridgePost,
        granularity: FoldGranularity::AggregateByBucket,
        currency: "USD".to_string(),
        decimals: 2,
        movements,
        sap_delta_minor: 0,
    }
}

fn parse_worksheet(doc: &TomlDoc) -> Result<AcctInputs, Refusal> {
    let book_id = top_req_str(doc, "book_id")?.to_string();
    let site_id = top_req_str(doc, "site_id")?.to_string();
    let company_code = top_opt_str(doc, "company_code")?
        .unwrap_or("1000")
        .to_string();
    let period = top_req_str(doc, "period")?.to_string();
    let effective_date = top_req_str(doc, "effective_date")?.to_string();
    let lor_raw = top_opt_str(doc, "ledger_of_record")?.unwrap_or("fa");
    let ledger_of_record = LedgerOfRecord::parse(lor_raw)
        .map_err(|e| invalid_input(format!("invalid ledger_of_record '{lor_raw}': {e}")))?;
    let trunk_channel = match top_opt_str(doc, "trunk_channel")?.unwrap_or("bridge_post") {
        "bridge_post" => TrunkChannel::BridgePost,
        "erp_mirror" => TrunkChannel::ErpMirror,
        other => {
            return Err(invalid_input(format!(
                "unknown trunk_channel '{other}' (expected bridge_post|erp_mirror)"
            )));
        }
    };
    let granularity = match top_opt_str(doc, "granularity")?.unwrap_or("aggregate_by_bucket") {
        "aggregate_by_bucket" => FoldGranularity::AggregateByBucket,
        "per_movement_slice" => FoldGranularity::PerMovementSlice,
        other => {
            return Err(invalid_input(format!(
                "unknown granularity '{other}' (expected aggregate_by_bucket|per_movement_slice)"
            )));
        }
    };
    let currency = top_opt_str(doc, "currency")?.unwrap_or("USD").to_string();
    let decimals = u8::try_from(top_req_u64(doc, "decimals")?)
        .map_err(|_| invalid_input("decimals must be 0..=255"))?;
    let sap_delta_minor = match doc.top_get("sap_delta_minor").map(|f| &f.value) {
        Some(fmine_registry::toml_subset::TomlValue::Int(i)) => i128::from(*i),
        Some(_) => return Err(invalid_input("sap_delta_minor must be an integer")),
        None => 0,
    };

    let mut movements = Vec::new();
    let batch_digest = sha256(format!("{book_id}:{period}:{effective_date}").as_bytes());
    let mut seq = 1u32;
    for row in doc.rows_of("movement") {
        let amount = i128::from(row_req_u64(row, "amount_minor")?);
        let debit_acct = row_req_str(row, "debit_account")?.to_string();
        let credit_acct = row_req_str(row, "credit_account")?.to_string();
        let dim = DimensionTag {
            kind_id: 1,
            key: "site".to_string(),
            value: site_id.clone(),
        };
        let d_seq = seq;
        seq = seq.saturating_add(1);
        let c_seq = seq;
        seq = seq.saturating_add(1);
        movements.push(SourceMovement {
            movement_id: row_req_str(row, "movement_id")?.to_string(),
            cost_center: row_opt_str(row, "cost_center")?
                .unwrap_or("CC-OPS")
                .to_string(),
            product: row_opt_str(row, "product")?.unwrap_or("AU").to_string(),
            lines: vec![
                SourceLine {
                    ledger_batch_digest: batch_digest,
                    line_seq: d_seq,
                    account: debit_acct,
                    side: PostingSide::Debit,
                    unit: currency.clone(),
                    amount_minor: amount,
                    dimensions: vec![dim.clone()],
                },
                SourceLine {
                    ledger_batch_digest: batch_digest,
                    line_seq: c_seq,
                    account: credit_acct,
                    side: PostingSide::Credit,
                    unit: currency.clone(),
                    amount_minor: amount,
                    dimensions: vec![dim],
                },
            ],
        });
    }
    if movements.is_empty() {
        return Err(invalid_input(
            "acct worksheet requires at least one [[movement]] row",
        ));
    }
    Ok(AcctInputs {
        book_id,
        site_id,
        company_code,
        period,
        effective_date,
        ledger_of_record,
        trunk_channel,
        granularity,
        currency,
        decimals,
        movements,
        sap_delta_minor,
    })
}

pub(super) fn execute(input: &SliceInput, root: &Path) -> Envelope {
    let (mode, source_json, ai) = match input {
        SliceInput::Synthetic => ("synthetic", "null".to_string(), synthetic_inputs()),
        SliceInput::Worksheet(path) => {
            match load_worksheet(root, path, "acct check worksheet", SCHEMA)
                .and_then(|(doc, src)| parse_worksheet(&doc).map(|a| (src, a)))
            {
                Ok((src, a)) => ("worksheet", src, a),
                Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
            }
        }
    };

    // 1. Validate the real workspace posting automaton (A1 reachability & obligation conservation).
    let automaton = match PostingAutomaton::load_from_root(root) {
        Ok(a) => a,
        Err(e) => {
            return Envelope::refused(
                VERB,
                Refusal::new(
                    RefusalCode::InputMissingOrUnreadable506,
                    format!("posting_automaton.toml load failed: {e}"),
                ),
                default_next_actions(),
            );
        }
    };
    let a1 = match check_a1(&automaton) {
        Ok(r) => r,
        Err(errs) => {
            return Envelope::refused(
                VERB,
                Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!("posting automaton A1 check failed: {}", errs.join("; ")),
                ),
                default_next_actions(),
            );
        }
    };

    // Optional count from workspace books.toml if present.
    let workspace_books_count = BooksRegistry::load_from_root(root)
        .ok()
        .map(|reg| reg.books.len());

    // 2. Fold movements into FMT-POST-1 batches with FA-ACC-04 wire check + binary round-trip.
    let mut unit_decimals = BTreeMap::new();
    unit_decimals.insert(ai.currency.clone(), ai.decimals);
    let req = FoldSlotRequest {
        book_id: ai.book_id.clone(),
        slot_kind: "extsub".to_string(),
        site_id: ai.site_id.clone(),
        family_or_step: "ore".to_string(),
        period: ai.period.clone(),
        generation: 0,
        effective_date: ai.effective_date.clone(),
        feed: "fmine.ore.v1".to_string(),
        unit_decimals,
        granularity: ai.granularity,
    };
    let folded = match fold_slot(&req, &ai.movements) {
        Ok(f) => f,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };
    let mut verified_batches_json = Vec::with_capacity(folded.batches.len());
    let mut max_wire_bytes = 0usize;
    let mut roundtrip_verified = true;
    for batch in &folded.batches {
        let verified_digest = match verify_folded_batch(batch) {
            Ok(d) => d,
            Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
        };
        let encoded = match encode_fmt_post_1(batch) {
            Ok(b) => b,
            Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
        };
        let decoded = match decode_fmt_post_1(&encoded) {
            Ok(d) => d,
            Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
        };
        if decoded.batch_digest != batch.batch_digest || verified_digest != batch.batch_digest {
            roundtrip_verified = false;
        }
        let recomputed_wire = fa_external_detail_wire_bytes(
            &batch.feed,
            &batch.batch_key,
            batch.rows.iter().map(|r| r.key.dimensions.len()),
        );
        max_wire_bytes = max_wire_bytes.max(batch.fa_wire_bytes);
        verified_batches_json.push(format!(
            "{{\"idempotency_key\":{},\"split_label\":{},\"rows\":{},\"summary_legs\":{},\"fa_wire_bytes\":{},\"recomputed_wire_bytes\":{},\"fmt_post_1_bytes\":{},\"batch_digest\":{}}}",
            js(&batch.idempotency_key),
            js(&batch.split_label),
            batch.rows.len(),
            batch.summary_legs.len(),
            batch.fa_wire_bytes,
            recomputed_wire,
            encoded.len(),
            js(&batch.batch_digest.to_string()),
        ));
    }

    let first_batch = match folded.batches.first() {
        Some(b) => b,
        None => {
            return Envelope::refused(
                VERB,
                invalid_input("fold_slot returned zero batches"),
                default_next_actions(),
            );
        }
    };

    // 3. Enforce I3 trunk-guard rule on the declared (ledger_of_record, trunk_channel) pair.
    let book_row = BookRow {
        book_id: ai.book_id.clone(),
        site: ai.site_id.clone(),
        legal_entity: format!("LE-{}", ai.company_code),
        ledger_of_record: ai.ledger_of_record,
    };
    let intent = TrunkPostIntent {
        book_id: ai.book_id.clone(),
        period: ai.period.clone(),
        idempotency_key: first_batch.idempotency_key.clone(),
        intent_path: format!("workpapers/{}.post1", first_batch.batch_key),
        workpaper_digest: first_batch.batch_digest.0,
    };
    let trunk_cmd = match plan_trunk_post(&book_row, ai.trunk_channel, &intent) {
        Ok(c) => c,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };

    // 4. Run ERP I2 period match on the folded summary legs.
    let wp_legs: Vec<PostingLeg> = first_batch
        .summary_legs
        .iter()
        .map(|l| PostingLeg {
            account: l.key.account.clone(),
            signed_minor: match l.key.side {
                PostingSide::Debit => l.amount_minor,
                PostingSide::Credit => -l.amount_minor,
            },
        })
        .collect();
    let token = derive_token(&first_batch.idempotency_key, &first_batch.batch_digest.0);
    let workpaper = ReviewedWorkpaper {
        book_id: ai.book_id.clone(),
        period: ai.period.clone(),
        idempotency_key: first_batch.idempotency_key.clone(),
        workpaper_digest: first_batch.batch_digest.0,
        token: token.clone(),
        legs: wp_legs.clone(),
    };
    let mut sap_lines = Vec::with_capacity(wp_legs.len());
    for (idx, leg) in wp_legs.iter().enumerate() {
        let amt = if idx == 0 {
            leg.signed_minor + ai.sap_delta_minor
        } else {
            leg.signed_minor
        };
        sap_lines.push(SapLine {
            book_id: ai.book_id.clone(),
            company_code: ai.company_code.clone(),
            period: ai.period.clone(),
            doc_ref: "SAP-DOC-0001".to_string(),
            doc_type: "ZFM".to_string(),
            token: Some(token.as_str().to_string()),
            account: leg.account.clone(),
            signed_minor: amt,
            reversed_doc_ref: None,
        });
    }
    let profile = SiteExtractProfile {
        token_column: "XBLNR".to_string(),
        fm_doc_type: "ZFM".to_string(),
    };
    let match_rep = match match_period(&profile, &[workpaper], &sap_lines) {
        Ok(m) => m,
        Err(r) => return Envelope::refused(VERB, r, default_next_actions()),
    };

    let by_state_json = match_rep
        .by_state
        .iter()
        .map(|(&st, &cnt)| format!("{}:{cnt}", js(match_state_str(st))))
        .collect::<Vec<_>>()
        .join(",");
    let cert_hex = first_batch.batch_digest.to_string();
    let books_json = workspace_books_count.map_or_else(|| "null".to_string(), |n| n.to_string());

    let payload = format!(
        "{{\"schema\":{},\"mode\":{},\"source\":{source_json},\"automaton\":{{\"automaton_id\":{},\"schema_version\":{},\"states_total\":{},\"transitions_total\":{},\"reachable_states\":{},\"fa_reachable_states\":{},\"erp_reachable_states\":{},\"max_live_obligations\":{},\"a1_passed\":true}},\"workspace_books_count\":{books_json},\"merkle_fold\":{{\"batch_count\":{},\"was_split\":{},\"max_fa_wire_bytes\":{},\"fa_acc_04_within_limit\":{},\"fmt_post_1_roundtrip_verified\":{},\"batches\":[{}]}},\"trunk_guard\":{{\"book_id\":{},\"channel\":{},\"idempotency_key\":{},\"authorized_for_review_only\":true}},\"erp_match\":{{\"workpaper_count\":{},\"sap_line_count\":{},\"i2_accounting_identity_holds\":{},\"i2_closed\":{},\"by_state\":{{{by_state_json}}}}}}}",
        js(SCHEMA),
        js(mode),
        js(&automaton.automaton_id),
        automaton.schema_version,
        a1.states_total,
        a1.transitions_total,
        a1.reachable_states,
        a1.fa_reachable_states,
        a1.erp_reachable_states,
        a1.max_live_obligations,
        folded.batches.len(),
        folded.was_split,
        max_wire_bytes,
        max_wire_bytes <= 8192,
        roundtrip_verified,
        verified_batches_json.join(","),
        js(&trunk_cmd.book_id),
        js(match trunk_cmd.channel {
            TrunkChannel::BridgePost => "bridge_post",
            TrunkChannel::ErpMirror => "erp_mirror",
        }),
        js(&trunk_cmd.idempotency_key),
        match_rep.workpaper_count,
        match_rep.sap_line_count,
        match_rep.i2_accounting_identity_holds,
        match_rep.i2_closed,
    );
    let md = format!(
        "# Accounting Bridge Verification (`{}` / `{}`)\n\n- Mode: `{mode}`\n- Posting automaton `{}`: A1 PASS (`{}` states, `{}` transitions, max live obligations `{}`)\n- Merkle fold: `{}` batch(es), max wire `{} B` (`<= 8192 B`), FMT-POST-1 roundtrip `{roundtrip_verified}`\n- ERP I2 match: identity holds `{}`, closed `{}`\n- Primary batch digest: `{cert_hex}`\n\n{NO_CLAIM}\n",
        ai.book_id,
        ai.period,
        automaton.automaton_id,
        a1.states_total,
        a1.transitions_total,
        a1.max_live_obligations,
        folded.batches.len(),
        max_wire_bytes,
        match_rep.i2_accounting_identity_holds,
        match_rep.i2_closed,
    );
    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(cert_hex);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    env
}
