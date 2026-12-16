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
use fmine_fa_bridge::mirror::{
    build_mirror_idempotency_key, compute_erp_trial_balance, compute_extract_digest,
    group_and_validate_erp_documents, mirror_currency_scale,
};
use fmine_fa_bridge::token::{SiteExtractProfile, TokenRegistry, issue_token};
use fmine_fa_bridge::trunk_guard::{TrunkChannel, TrunkPostIntent, plan_trunk_post};
use fmine_registry::books::{BookRow, BooksRegistry, LedgerOfRecord};
use fmine_registry::toml_subset::TomlDoc;

use crate::geotech::{
    SliceInput, default_next_actions, fmt_str_array, invalid_input, load_worksheet,
    parse_slice_args, row_opt_i64, row_opt_str, row_req_str, row_req_u64, top_opt_str, top_req_str,
    top_req_u64,
};
use crate::worksheet_input::markdown_cell;
use crate::{Envelope, json_string as js};

pub(super) const VERB: &str = "acct check";
pub(super) const USAGE: &str = "acct check (--synthetic | --input <worksheet.toml>)";
pub(super) const SCHEMA: &str = "fmine.acct-check.v1";

const NO_CLAIM: &str = "Read-only review of declared movements and supplied or simulated lines. No proof of extract completeness, human review, FA trial-balance parity or posting authority. Never invokes franken_accounting or mutates any ledger (INV-002).";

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
    evidence_class: &'static str,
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
    sap_lines: Vec<SapLine>,
    fm_doc_type: String,
    simulated_delta: Option<i128>,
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
                    amount_minor: 12_500_000,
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
                    amount_minor: 12_500_000,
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
                    amount_minor: 8_450_000,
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
                    amount_minor: 8_450_000,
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
        evidence_class: "synthetic",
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
        sap_lines: Vec::new(),
        fm_doc_type: "ZFM".into(),
        simulated_delta: Some(0),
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
    let simulated_delta = match doc.top_get("sap_delta_minor").map(|f| &f.value) {
        Some(fmine_registry::toml_subset::TomlValue::Int(i)) => Some(i128::from(*i)),
        Some(_) => return Err(invalid_input("sap_delta_minor must be an integer")),
        None => None,
    };
    let evidence_class = match top_opt_str(doc, "evidence_class")? {
        Some("synthetic") => "synthetic",
        Some("assumed") | None if simulated_delta.is_none() => "assumed",
        None => "synthetic",
        _ => {
            return Err(invalid_input(
                "worksheet evidence must be assumed or synthetic, simulations are synthetic",
            ));
        }
    };
    if doc
        .rows
        .iter()
        .any(|r| !matches!(r.table.as_str(), "movement" | "sap_line"))
    {
        return Err(invalid_input(
            "acct check accepts only [[movement]] and [[sap_line]]",
        ));
    }
    let fm_doc_type = if ledger_of_record.is_erp() && trunk_channel == TrunkChannel::ErpMirror {
        if simulated_delta.is_some() {
            return Err(invalid_input(
                "sap_delta_minor is a simulation control for FA books only",
            ));
        }
        top_req_str(doc, "company_code")?;
        top_req_str(doc, "currency")?;
        if mirror_currency_scale(&currency)? != decimals {
            return Err(invalid_input("decimals differ from the ERP currency scale"));
        }
        top_req_str(doc, "fm_doc_type")?.to_owned()
    } else {
        "ZFM".into()
    };
    let mut sap_lines = Vec::new();
    for row in doc.rows_of("sap_line") {
        if !ledger_of_record.is_erp() {
            return Err(invalid_input("SAP lines require an ERP book"));
        }
        if simulated_delta.is_some() || row_req_str(row, "currency")? != currency {
            return Err(invalid_input(
                "SAP lines require the worksheet currency and no simulation",
            ));
        }
        // DESIGN. Admit only sanitized postings. Do not silently drop reversal metadata or a misspelled token.
        if row.fields.iter().any(|f| {
            !matches!(
                f.key.as_str(),
                "book_id"
                    | "company_code"
                    | "period"
                    | "currency"
                    | "doc_ref"
                    | "doc_type"
                    | "token"
                    | "account"
                    | "signed_minor"
            )
        }) {
            return Err(invalid_input(
                "unsupported SAP field, supply only ordinary sanitized posting lines",
            ));
        }
        sap_lines.push(SapLine {
            book_id: row_req_str(row, "book_id")?.into(),
            company_code: row_req_str(row, "company_code")?.into(),
            period: row_req_str(row, "period")?.into(),
            doc_ref: row_req_str(row, "doc_ref")?.into(),
            doc_type: row_req_str(row, "doc_type")?.into(),
            token: row_opt_str(row, "token")?
                .map(str::trim)
                .filter(|t| !t.is_empty())
                .map(str::to_owned),
            account: row_req_str(row, "account")?.into(),
            signed_minor: i128::from(
                row_opt_i64(row, "signed_minor")?
                    .ok_or_else(|| invalid_input("missing SAP signed_minor"))?,
            ),
            reversed_doc_ref: None,
        });
    }

    let mut movements = Vec::new();
    let batch_digest = sha256(format!("{book_id}:{period}:{effective_date}").as_bytes());
    let mut seq = 1u32;
    for row in doc.rows_of("movement") {
        if row.fields.iter().any(|f| {
            !matches!(
                f.key.as_str(),
                "movement_id"
                    | "cost_center"
                    | "product"
                    | "debit_account"
                    | "credit_account"
                    | "amount_minor"
            )
        }) {
            return Err(invalid_input(
                "unsupported movement field, declare currency and scope on the worksheet",
            ));
        }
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
        evidence_class,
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
        sap_lines,
        fm_doc_type,
        simulated_delta,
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

    review(mode, &source_json, ai, root)
        .unwrap_or_else(|r| Envelope::refused(VERB, r, default_next_actions()))
}

fn balances_json(balances: &BTreeMap<String, i128>) -> String {
    let entries = balances
        .iter()
        .map(|(account, n)| format!(r#"{}:"{n}""#, js(account)))
        .collect::<Vec<_>>()
        .join(",");
    format!("{{{entries}}}")
}

fn review(mode: &str, source_json: &str, ai: AcctInputs, root: &Path) -> Result<Envelope, Refusal> {
    // 1. Validate the real workspace posting automaton (A1 reachability & obligation conservation).
    let automaton = PostingAutomaton::load_from_root(root).map_err(|e| {
        Refusal::new(
            RefusalCode::InputMissingOrUnreadable506,
            format!("posting_automaton.toml load failed: {e}"),
        )
    })?;
    let a1 = check_a1(&automaton).map_err(|errs| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("posting automaton A1 check failed: {}", errs.join("; ")),
        )
    })?;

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
    let folded = fold_slot(&req, &ai.movements)?;
    let mut tokens = TokenRegistry::new();
    let mut workpapers = Vec::with_capacity(folded.batches.len());
    let mut verified_batches_json = Vec::with_capacity(folded.batches.len());
    let mut max_wire_bytes = 0usize;
    for batch in &folded.batches {
        let verified_digest = verify_folded_batch(batch)?;
        let encoded = encode_fmt_post_1(batch)?;
        let decoded = decode_fmt_post_1(&encoded)?;
        if decoded.batch_digest != batch.batch_digest || verified_digest != batch.batch_digest {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "FMT-POST-1 round trip changed a workpaper digest",
            ));
        }
        let token = issue_token(
            &ai.book_id,
            &batch.idempotency_key,
            verified_digest.0,
            &mut tokens,
        )?;
        let recomputed_wire = fa_external_detail_wire_bytes(
            &batch.feed,
            &batch.batch_key,
            batch.rows.iter().map(|r| r.key.dimensions.len()),
        );
        max_wire_bytes = max_wire_bytes.max(batch.fa_wire_bytes);
        verified_batches_json.push(format!(
            "{{\"idempotency_key\":{},\"split_label\":{},\"rows\":{},\"summary_legs\":{},\"fa_wire_bytes\":{},\"recomputed_wire_bytes\":{},\"fmt_post_1_bytes\":{},\"batch_digest\":{},\"origin_token\":{}}}",
            js(&batch.idempotency_key),
            js(&batch.split_label),
            batch.rows.len(),
            batch.summary_legs.len(),
            batch.fa_wire_bytes,
            recomputed_wire,
            encoded.len(),
            js(&batch.batch_digest.to_string()),
            js(token.as_str()),
        ));
        workpapers.push(ReviewedWorkpaper {
            book_id: ai.book_id.clone(),
            period: ai.period.clone(),
            idempotency_key: batch.idempotency_key.clone(),
            workpaper_digest: verified_digest.0,
            token,
            legs: batch
                .summary_legs
                .iter()
                .map(|l| PostingLeg {
                    account: l.key.account.clone(),
                    signed_minor: match l.key.side {
                        PostingSide::Debit => l.amount_minor,
                        PostingSide::Credit => -l.amount_minor,
                    },
                })
                .collect(),
        });
    }
    let first_batch = folded
        .batches
        .first()
        .ok_or_else(|| invalid_input("empty posting fold"))?;

    // 3. Enforce I3 trunk-guard rule on the declared (ledger_of_record, trunk_channel) pair.
    let book_row = BookRow {
        book_id: ai.book_id.clone(),
        site: ai.site_id.clone(),
        legal_entity: format!("LE-{}", ai.company_code),
        ledger_of_record: ai.ledger_of_record,
    };
    let mut sap_lines = ai.sap_lines;
    let digest = compute_extract_digest(&ai.book_id, &ai.company_code, &ai.period, &sap_lines);
    let (key, path, evidence) = match ai.trunk_channel {
        TrunkChannel::BridgePost => (
            first_batch.idempotency_key.clone(),
            format!("workpapers/{}.post1", first_batch.batch_key),
            first_batch.batch_digest,
        ),
        TrunkChannel::ErpMirror => (
            build_mirror_idempotency_key(&ai.book_id, &ai.company_code, &ai.period, 0, None)?,
            format!("extracts/{digest}"),
            digest,
        ),
    };
    let intent = TrunkPostIntent {
        book_id: ai.book_id.clone(),
        period: ai.period.clone(),
        idempotency_key: key,
        intent_path: path,
        workpaper_digest: evidence.0,
    };
    let trunk_cmd = plan_trunk_post(&book_row, ai.trunk_channel, &intent)?;

    // 4. Only an explicit simulation may construct observations from the workpapers.
    let (basis, extract, totals) = if let Some(delta) = ai.simulated_delta {
        for (i, wp) in workpapers.iter().enumerate() {
            for leg in &wp.legs {
                let adjustment = if sap_lines.is_empty() { delta } else { 0 };
                sap_lines.push(SapLine {
                    book_id: ai.book_id.clone(),
                    company_code: ai.company_code.clone(),
                    period: ai.period.clone(),
                    doc_ref: format!("SIM-{}", i + 1),
                    doc_type: "ZFM".into(),
                    token: Some(wp.token.as_str().into()),
                    account: leg.account.clone(),
                    signed_minor: leg.signed_minor + adjustment,
                    reversed_doc_ref: None,
                });
            }
        }
        ("simulated", "null".into(), "null".into())
    } else if sap_lines.is_empty() {
        ("no_extract", "null".into(), "null".into())
    } else {
        let docs =
            group_and_validate_erp_documents(&book_row, &ai.company_code, &ai.period, &sap_lines)?;
        let tb = compute_erp_trial_balance(&docs)?;
        ("declared", js(&digest.to_string()), balances_json(&tb))
    };
    let profile = SiteExtractProfile::new("token", ai.fm_doc_type)?;
    let match_rep = match_period(&profile, &workpapers, &sap_lines)?;
    let items = match_rep.items.iter().map(|item| format!(
        r#"{{"token":{},"state":{},"doc_refs":{},"workpaper_minor":{},"sap_minor":{},"residual_minor":{}}}"#,
        item.token.as_deref().map_or_else(|| "null".into(), js),
        js(match_state_str(item.state)), fmt_str_array(&item.doc_refs),
        balances_json(&item.workpaper_by_account), balances_json(&item.sap_by_account),
        balances_json(&item.residual_by_account)
    )).collect::<Vec<_>>().join(",");

    let proposals = match_rep
        .proposals
        .iter()
        .map(|p| {
            format!(
                r#"{{"doc_ref":{},"candidate_token":{},"requires_human_review":true}}"#,
                js(&p.doc_ref),
                js(p.candidate_token.as_str())
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let by_state_json = match_rep
        .by_state
        .iter()
        .map(|(&st, &cnt)| format!("{}:{cnt}", js(match_state_str(st))))
        .collect::<Vec<_>>()
        .join(",");
    let books_json = workspace_books_count.map_or_else(|| "null".to_string(), |n| n.to_string());

    let review_fields = format!(
        "\"schema\":{},\"mode\":{},\"evidence_class\":{},\"site_id\":{},\"effective_date\":{},\
         \"automaton\":{{\"automaton_id\":{},\"schema_version\":{},\"states_total\":{},\"transitions_total\":{},\
         \"reachable_states\":{},\"fa_reachable_states\":{},\"erp_reachable_states\":{},\"max_live_obligations\":{},\"a1_passed\":true}},\
         \"workspace_books_count\":{books_json},\"merkle_fold\":{{\"batch_count\":{},\"was_split\":{},\"max_fa_wire_bytes\":{},\
         \"fa_acc_04_within_limit\":{},\"fmt_post_1_roundtrip_verified\":true,\"batches\":[{}]}},\
         \"trunk_guard\":{{\"book_id\":{},\"ledger_of_record\":{},\"channel\":{},\"idempotency_key\":{},\"authorized_for_review_only\":true}},\
         \"erp_match\":{{\"basis\":\"{basis}\",\"company_code\":{},\"period\":{},\"currency\":{},\"decimals\":{},\"fm_doc_type\":{},\
         \"extract_digest\":{extract},\"erp_by_account_minor\":{totals},\"workpaper_count\":{},\"sap_line_count\":{},\
         \"i2_accounting_identity_holds\":{},\"i2_closed\":{},\"by_state\":{{{by_state_json}}},\"items\":[{items}],\"proposals\":[{proposals}]}}",
        js(SCHEMA),
        js(mode),
        js(ai.evidence_class),
        js(&ai.site_id),
        js(&ai.effective_date),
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
        verified_batches_json.join(","),
        js(&trunk_cmd.book_id),
        js(&book_row.ledger_of_record.to_string()),
        js(match trunk_cmd.channel {
            TrunkChannel::BridgePost => "bridge_post",
            TrunkChannel::ErpMirror => "erp_mirror",
        }),
        js(&trunk_cmd.idempotency_key),
        js(&ai.company_code),
        js(&ai.period),
        js(&ai.currency),
        ai.decimals,
        js(&profile.fm_doc_type),
        match_rep.workpaper_count,
        match_rep.sap_line_count,
        match_rep.i2_accounting_identity_holds,
        match_rep.i2_closed,
    );
    // DESIGN. Keep the exact worksheet hash as provenance. Bind the review to all splits and
    // the canonical extract so copying the worksheet or reordering SAP rows preserves the result.
    let cert_hex = sha256(format!("{{{review_fields}}}").as_bytes()).to_string();
    let payload = format!(r#"{{"source":{source_json},{review_fields}}}"#);
    let mut md = format!(
        "# Accounting review for {} / {}\n\n\
         - Input `{mode}` with `{}` evidence and ERP basis `{basis}`\n\
         - Posting automaton {} passed A1 ({} states, {} transitions, max {} live obligations)\n\
         - Verified {} batches with a maximum wire size of {} B and FMT-POST-1 round trips\n\
         - I2 identity holds `{}`, closed `{}`\n\
         - Review SHA-256 `{cert_hex}`\n\n{NO_CLAIM}\n\n\
         | Origin token | Documents | State | Workpaper minus ERP ({} minor units) |\n\
         |---|---|---|---|\n",
        markdown_cell(&ai.book_id),
        markdown_cell(&ai.period),
        ai.evidence_class,
        automaton.automaton_id,
        a1.states_total,
        a1.transitions_total,
        a1.max_live_obligations,
        folded.batches.len(),
        max_wire_bytes,
        match_rep.i2_accounting_identity_holds,
        match_rep.i2_closed,
        markdown_cell(&ai.currency),
    );
    for item in &match_rep.items {
        let residuals = item
            .residual_by_account
            .iter()
            .map(|(account, n)| format!("{} {n:+}", markdown_cell(account)))
            .collect::<Vec<_>>()
            .join(", ");
        md.push_str(&format!(
            "| {} | {} | {} | {residuals} |\n",
            markdown_cell(item.token.as_deref().unwrap_or("—")),
            markdown_cell(&item.doc_refs.join(", ")),
            match_state_str(item.state)
        ));
    }
    if !match_rep.proposals.is_empty() {
        md.push_str("\n## Controller review required\n\nThe accounts and amounts agree. Confirm the missing reference against the original documents before treating these as matches.\n\n");
        for p in &match_rep.proposals {
            md.push_str(&format!(
                "- Check document {} against token `{}`.\n",
                markdown_cell(&p.doc_ref),
                p.candidate_token
            ));
        }
    }
    let mut env = Envelope::ok(VERB, payload, default_next_actions());
    env.certificate = Some(cert_hex);
    env.no_claim = Some(NO_CLAIM);
    env.rendered_markdown = Some(md);
    Ok(env)
}
