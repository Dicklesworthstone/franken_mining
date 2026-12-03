//! Pure integer-minor-unit SAP extract matcher and Identity I2 report (`ADR-ERP-MIRROR-01`, `bd-l7mc.2`).
//!
//! All money amounts use signed integer minor units (`i128`: Debit positive `+`, Credit negative `-`).
//! There are zero floats, zero ERP calls, zero FA calls, and zero personal SAP user fields anywhere in
//! the matcher's data model.
//!
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet};

use fmine_core::hash::{Digest32, blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};

use crate::token::{SiteExtractProfile, Token};

/// One accounting leg in exact signed minor units (`+` debit, `-` credit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostingLeg {
    pub account: String,
    /// Signed amount in minor units: Debit `> 0`, Credit `< 0`.
    pub signed_minor: i128,
}

impl PostingLeg {
    /// Constructs a debit leg (`+minor_units`).
    #[must_use]
    pub fn debit(account: impl Into<String>, minor_units: i128) -> Self {
        Self {
            account: account.into(),
            signed_minor: minor_units.saturating_abs(),
        }
    }

    /// Constructs a credit leg (`-minor_units`).
    #[must_use]
    pub fn credit(account: impl Into<String>, minor_units: i128) -> Self {
        Self {
            account: account.into(),
            signed_minor: -minor_units.saturating_abs(),
        }
    }
}

/// Reviewed FrankenMining Workpaper handed to controllers for ERP posting (`bd-l7mc.2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewedWorkpaper {
    pub book_id: String,
    pub period: String,
    pub idempotency_key: String,
    pub workpaper_digest: [u8; 32],
    pub token: Token,
    pub legs: Vec<PostingLeg>,
}

/// Raw SAP extract row at the ingest boundary. Personal SAP user fields (`sap_user_name`) are
/// dropped immediately by [`SapLine::from_raw_extract`] and never stored or logged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawSapExtractRow {
    pub book_id: String,
    pub company_code: String,
    pub period: String,
    pub doc_ref: String,
    pub doc_type: String,
    pub token_field: Option<String>,
    pub account: String,
    pub signed_minor: i128,
    pub reversed_doc_ref: Option<String>,
    /// Raw personal SAP user field (e.g. `USNAM` / `CREATED_BY`); dropped on ingest.
    pub sap_user_name: Option<String>,
}

/// Sanitized SAP line consumed by [`match_period`]; contains no personal SAP user fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SapLine {
    pub book_id: String,
    pub company_code: String,
    pub period: String,
    pub doc_ref: String,
    pub doc_type: String,
    pub token: Option<String>,
    pub account: String,
    /// Signed amount in minor units: Debit `> 0`, Credit `< 0`.
    pub signed_minor: i128,
    /// When this line belongs to a reversal document, names the original `doc_ref` it reverses.
    pub reversed_doc_ref: Option<String>,
}

impl SapLine {
    /// Sanitizes a raw SAP extract row into a [`SapLine`], dropping personal user fields.
    #[must_use]
    pub fn from_raw_extract(raw: RawSapExtractRow, _profile: &SiteExtractProfile) -> Self {
        let _dropped_personal_user = raw.sap_user_name;
        let token = raw
            .token_field
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let reversed_doc_ref = raw
            .reversed_doc_ref
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Self {
            book_id: raw.book_id,
            company_code: raw.company_code,
            period: raw.period,
            doc_ref: raw.doc_ref,
            doc_type: raw.doc_type,
            token,
            account: raw.account,
            signed_minor: raw.signed_minor,
            reversed_doc_ref,
        }
    }
}

pub(crate) fn append_extract_field(bytes: &mut Vec<u8>, text: &str) {
    bytes.extend_from_slice(&(text.len() as u32).to_le_bytes());
    bytes.extend_from_slice(text.as_bytes());
}

/// Canonical sanitized rows shared by the matcher and mirror digest.
pub(crate) fn append_extract_rows(bytes: &mut Vec<u8>, lines: &[SapLine]) {
    let mut rows: Vec<_> = lines
        .iter()
        .map(|line| {
            (
                line.book_id.as_str(),
                line.company_code.as_str(),
                line.period.as_str(),
                line.doc_ref.as_str(),
                line.doc_type.as_str(),
                line.token.as_deref().unwrap_or(""),
                line.account.as_str(),
                line.signed_minor,
                line.reversed_doc_ref.as_deref().unwrap_or(""),
            )
        })
        .collect();
    rows.sort_unstable();
    bytes.extend_from_slice(&(rows.len() as u64).to_le_bytes());
    for (book, company, period, doc, doc_type, token, account, minor, reversal) in rows {
        for field in [book, company, period, doc, doc_type, token, account] {
            append_extract_field(bytes, field);
        }
        bytes.extend_from_slice(&minor.to_le_bytes());
        append_extract_field(bytes, reversal);
    }
}

/// Explicit human confirmation binding a `DocTypeWithoutToken` SAP document to a `Proposal`.
///
/// A `Proposal` NEVER auto-confirms; only a matching [`ManualMatchAttestation`] advances a
/// Workpaper to [`MatchState::MatchedByAttestation`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualMatchAttestation {
    pub book_id: String,
    pub period: String,
    pub doc_ref: String,
    pub token: Token,
    pub workpaper_digest: [u8; 32],
    /// Non-personal principal/role reference (e.g. `"role:controller-syn1"`).
    pub attestor_role: String,
    pub attested_at_epoch_ns: i128,
}

/// Reconciliation state emitted per Workpaper or exceptional SAP document (`bd-l7mc.2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MatchState {
    Matched,
    MatchedByAttestation,
    AmountDiffers,
    Partial,
    Duplicate,
    Reversed,
    Unposted,
    ForeignToken,
    DocTypeWithoutToken,
    TokenWithoutDocType,
}

impl MatchState {
    /// Canonical stable string name used in JSON debug logs.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Matched => "Matched",
            Self::MatchedByAttestation => "MatchedByAttestation",
            Self::AmountDiffers => "AmountDiffers",
            Self::Partial => "Partial",
            Self::Duplicate => "Duplicate",
            Self::Reversed => "Reversed",
            Self::Unposted => "Unposted",
            Self::ForeignToken => "ForeignToken",
            Self::DocTypeWithoutToken => "DocTypeWithoutToken",
            Self::TokenWithoutDocType => "TokenWithoutDocType",
        }
    }
}

/// Recorded link between an original SAP document and its reversal document (never silently dropped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReversalLink {
    pub original_doc_ref: String,
    pub reversal_doc_ref: String,
    /// `true` iff the sum of lines in `original_doc_ref` and `reversal_doc_ref` nets to zero on
    /// every account.
    pub fully_cancelled: bool,
}

/// Candidate match found by exact account-leg equality between an `Unposted` Workpaper and a
/// `DocTypeWithoutToken` SAP document. Advisory only until explicitly confirmed by a human.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    pub book_id: String,
    pub period: String,
    pub doc_ref: String,
    pub candidate_token: Token,
    pub workpaper_idempotency_key: String,
    pub workpaper_digest: [u8; 32],
    pub legs_by_account: BTreeMap<String, i128>,
}

/// One reconciled Workpaper or exceptional SAP item in [`MatchReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchItem {
    pub book_id: String,
    pub period: String,
    /// Issued Workpaper token, foreign token string, or `None` for `DocTypeWithoutToken`.
    pub token: Option<String>,
    pub workpaper_idempotency_key: Option<String>,
    /// Exact digest of the reviewed Workpaper; absent on SAP-only exceptions.
    pub workpaper_digest: Option<[u8; 32]>,
    pub state: MatchState,
    /// Distinct SAP document references associated with this item (sorted).
    pub doc_refs: Vec<String>,
    /// Explicit reversal pairs joined through `reversed_doc_ref` (never dropped).
    pub reversal_links: Vec<ReversalLink>,
    /// Reviewed Workpaper amounts by account (`+` debit, `-` credit).
    pub workpaper_by_account: BTreeMap<String, i128>,
    /// Active (non-cancelled) SAP posted amounts by account (`+` debit, `-` credit).
    pub sap_by_account: BTreeMap<String, i128>,
    /// Exact per-account residual `workpaper_by_account[a] - sap_by_account[a]`.
    pub residual_by_account: BTreeMap<String, i128>,
    /// Gross debit volume of the Workpaper (`sum of positive account balances`), minor units.
    pub workpaper_minor: i128,
    /// Gross debit volume of active SAP postings (`sum of positive account balances`), minor units.
    pub sap_minor: i128,
    /// `workpaper_minor - sap_minor`, minor units.
    pub residual_minor: i128,
    /// Explicit human attestation when `state == MatchState::MatchedByAttestation`.
    pub attestation: Option<ManualMatchAttestation>,
}

/// Per-account exact Identity `I2` breakdown in signed integer minor units (`+` debit, `-` credit).
///
/// Exact accounting identity:
/// `reviewed_minor == matched_minor + proposed_minor + sap_exception_posted_minor + unmatched_residual_minor`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccountI2 {
    /// Total reviewed Workpaper net signed amount on this account.
    pub reviewed_minor: i128,
    /// Net signed amount matched (`Matched` + `MatchedByAttestation`).
    pub matched_minor: i128,
    /// Net signed amount on `Unposted` Workpapers backed by an unambiguous `Proposal`.
    pub proposed_minor: i128,
    /// Net signed SAP amount posted under non-matched exception states (`AmountDiffers`, `Partial`,
    /// `Duplicate`, `TokenWithoutDocType`, uncancelled reversals).
    pub sap_exception_posted_minor: i128,
    /// Exact residual (`reviewed - sap`) across exceptions plus `Unposted` items without a proposal.
    pub unmatched_residual_minor: i128,
}

impl AccountI2 {
    /// Returns `true` iff the exact integer I2 bridge closes without overflow or unexplained gap.
    #[must_use]
    pub fn identity_holds(&self) -> bool {
        let sum = self
            .matched_minor
            .checked_add(self.proposed_minor)
            .and_then(|v| v.checked_add(self.sap_exception_posted_minor))
            .and_then(|v| v.checked_add(self.unmatched_residual_minor));
        sum == Some(self.reviewed_minor)
    }
}

/// Complete reconciliation report handed from `bd-l7mc.2` to `bd-l7mc.3`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchReport {
    /// Count of distinct reviewed Workpapers after exact replay coalescing.
    pub workpaper_count: usize,
    pub sap_line_count: usize,
    pub items: Vec<MatchItem>,
    pub proposals: Vec<Proposal>,
    pub by_state: BTreeMap<MatchState, usize>,
    /// Per-account exact Identity I2 breakdown.
    pub i2_by_account: BTreeMap<String, AccountI2>,
    /// `true` iff every account's exact I2 decomposition identity holds.
    pub i2_accounting_identity_holds: bool,
    /// `true` iff every Workpaper is `Matched` or `MatchedByAttestation`, zero exception items
    /// exist, and every account's I2 identity closes.
    pub i2_closed: bool,
    /// Digest of every canonical sanitized row consumed by the match.
    extract_rows_digest: Digest32,
}

impl MatchReport {
    pub(crate) fn matches_encoded_extract(&self, rows: &[u8]) -> bool {
        self.extract_rows_digest == blake3_hash(rows)
    }

    /// Looks up the primary [`MatchItem`] for a given token string.
    #[must_use]
    pub fn item_for_token(&self, token: &str) -> Option<&MatchItem> {
        self.items
            .iter()
            .find(|item| item.token.as_deref() == Some(token))
    }

    /// Formats the deterministic JSON debug report specified by `bd-l7mc.2`:
    /// one JSON line per item plus the final summary line.
    #[must_use]
    pub fn debug_log_lines(&self) -> Vec<String> {
        let mut lines = Vec::with_capacity(self.items.len() + 1);
        for item in &self.items {
            let token_json = match &item.token {
                Some(t) => format!("\"{}\"", json_escape(t)),
                None => "null".to_string(),
            };
            lines.push(format!(
                "{{\"book\":\"{}\",\"period\":\"{}\",\"token\":{token_json},\"state\":\"{}\",\
                 \"workpaper_minor\":{},\"sap_minor\":{},\"residual_minor\":{}}}",
                json_escape(&item.book_id),
                json_escape(&item.period),
                item.state.as_str(),
                item.workpaper_minor,
                item.sap_minor,
                item.residual_minor,
            ));
        }

        let by_state_entries: Vec<String> = self
            .by_state
            .iter()
            .map(|(st, count)| format!("\"{}\":{count}", st.as_str()))
            .collect();
        lines.push(format!(
            "{{\"workpapers\":{},\"sap_lines\":{},\"by_state\":{{{}}},\"i2_closed\":{}}}",
            self.workpaper_count,
            self.sap_line_count,
            by_state_entries.join(","),
            self.i2_closed
        ));
        lines
    }
}

type DocKey = (String, String, String);
type TokenKey = (String, String, String);
type WorkpaperKey = (String, String, String, String);
type FoldedDoc = (BTreeMap<String, i128>, Vec<ReversalLink>);

/// Reconciles reviewed Workpapers against SAP extract lines for a period with no manual
/// attestations (`bd-l7mc.2`). Proposals are emitted advisory-only and never auto-confirmed.
pub fn match_period(
    profile: &SiteExtractProfile,
    workpapers: &[ReviewedWorkpaper],
    sap_lines: &[SapLine],
) -> Result<MatchReport, Refusal> {
    match_period_with_attestations(profile, workpapers, sap_lines, &[])
}

/// Reconciles reviewed Workpapers against SAP extract lines, applying explicit human
/// [`ManualMatchAttestation`] confirmations only where they match a valid `Proposal`.
/// Identical Workpaper replays coalesce. A conflicting book/key or book/period/token
/// binding refuses the whole reconciliation.
pub fn match_period_with_attestations(
    profile: &SiteExtractProfile,
    workpapers: &[ReviewedWorkpaper],
    sap_lines: &[SapLine],
    attestations: &[ManualMatchAttestation],
) -> Result<MatchReport, Refusal> {
    // 1. Group SAP lines into documents keyed deterministically by (book_id, period, doc_ref).
    let mut docs: BTreeMap<(String, String, String), DocGroup<'_>> = BTreeMap::new();
    for line in sap_lines {
        let key = (
            line.book_id.clone(),
            line.period.clone(),
            line.doc_ref.clone(),
        );
        docs.entry(key)
            .or_insert_with(|| DocGroup {
                book_id: line.book_id.clone(),
                period: line.period.clone(),
                doc_ref: line.doc_ref.clone(),
                lines: Vec::new(),
            })
            .lines
            .push(line);
    }

    // 2. Join reversal documents to their originals through `reversed_doc_ref` BEFORE token grouping.
    let mut reversals_by_orig: BTreeMap<(String, String, String), Vec<String>> = BTreeMap::new();
    let mut joined_reversal_docs: BTreeSet<(String, String, String)> = BTreeSet::new();
    for (doc_key, group) in &docs {
        let targets: BTreeSet<&str> = group
            .lines
            .iter()
            .filter_map(|l| l.reversed_doc_ref.as_deref())
            .filter(|orig| !orig.is_empty() && *orig != group.doc_ref)
            .collect();
        if targets.len() == 1
            && let Some(orig_ref) = targets.into_iter().next()
        {
            let orig_key = (
                group.book_id.clone(),
                group.period.clone(),
                orig_ref.to_string(),
            );
            if docs.contains_key(&orig_key) {
                reversals_by_orig
                    .entry(orig_key)
                    .or_default()
                    .push(group.doc_ref.clone());
                joined_reversal_docs.insert(doc_key.clone());
            }
        }
    }

    // 3. Every immutable Workpaper and every token has one attribution in its scope.
    let mut wp_by_id = BTreeMap::new();
    let mut wp_by_key = BTreeMap::new();
    for wp in workpapers {
        let id = (wp.book_id.as_str(), wp.idempotency_key.as_str());
        if let Some(previous) = wp_by_id.insert(id, wp) {
            if previous != wp {
                return Err(Refusal::new(
                    RefusalCode::DigestMismatch505,
                    format!(
                        "conflicting reviewed Workpapers for book '{}' and key '{}'",
                        id.0, id.1
                    ),
                ));
            }
            continue;
        }
        let scoped_token = (
            wp.book_id.clone(),
            wp.period.clone(),
            wp.token.as_str().to_string(),
        );
        if wp_by_key.insert(scoped_token, wp).is_some() {
            return Err(Refusal::new(
                RefusalCode::NonIdentifiableAttribution104,
                format!(
                    "multiple reviewed Workpapers claim origin token '{}' in book '{}' period '{}'",
                    wp.token, wp.book_id, wp.period
                ),
            ));
        }
    }

    // 4. Bucket non-reversal documents into Workpaper tokens, ForeignToken, DocTypeWithoutToken, or ERP-native.
    let mut docs_for_wp: BTreeMap<TokenKey, Vec<DocKey>> = BTreeMap::new();
    let mut foreign_token_docs: BTreeMap<TokenKey, Vec<DocKey>> = BTreeMap::new();
    let mut doctype_without_token_docs: Vec<DocKey> = Vec::new();

    for (doc_key, group) in &docs {
        if joined_reversal_docs.contains(doc_key) {
            continue;
        }
        let tokens: BTreeSet<&str> = group
            .lines
            .iter()
            .filter_map(|l| l.token.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();

        if !tokens.is_empty() {
            for tok in tokens {
                let tok_key = (group.book_id.clone(), group.period.clone(), tok.to_string());
                if wp_by_key.contains_key(&tok_key) {
                    docs_for_wp
                        .entry(tok_key)
                        .or_default()
                        .push(doc_key.clone());
                } else {
                    foreign_token_docs
                        .entry(tok_key)
                        .or_default()
                        .push(doc_key.clone());
                }
            }
        }
        let has_untokened_fm_line = group.lines.iter().any(|l| {
            l.doc_type == profile.fm_doc_type
                && l.token.as_deref().map(str::trim).is_none_or(str::is_empty)
        });
        if has_untokened_fm_line {
            doctype_without_token_docs.push(doc_key.clone());
        }
    }

    // Precompute active (non-cancelled) untokened legs for each DocTypeWithoutToken document.
    let mut untokened_fm_docs: BTreeMap<DocKey, FoldedDoc> = BTreeMap::new();
    for doc_key in &doctype_without_token_docs {
        let (legs, rev_links, _has_active) =
            fold_doc_with_reversals(doc_key, None, &docs, &reversals_by_orig);
        untokened_fm_docs.insert(doc_key.clone(), (legs, rev_links));
    }

    // 5a. Pre-apply explicit human ManualMatchAttestations before generating any advisory Proposals
    // so an attested untokened document can never also be proposed to another Workpaper regardless
    // of Workpaper ordering.
    let mut items: Vec<MatchItem> = Vec::new();
    let mut proposals: Vec<Proposal> = Vec::new();
    let mut attested_untokened_docs: BTreeSet<(String, String, String)> = BTreeSet::new();
    let mut attested_wp_ids: BTreeMap<(String, String, String, String), ManualMatchAttestation> =
        BTreeMap::new();

    for (wp_key, wp) in &wp_by_key {
        if docs_for_wp.get(wp_key).is_some_and(|v| !v.is_empty()) {
            continue;
        }
        let wp_legs = fold_posting_legs(&wp.legs);
        let matching_att = attestations.iter().find(|att| {
            let dk = (wp.book_id.clone(), wp.period.clone(), att.doc_ref.clone());
            att.book_id == wp.book_id
                && att.period == wp.period
                && att.token == wp.token
                && att.workpaper_digest == wp.workpaper_digest
                && !attested_untokened_docs.contains(&dk)
                && untokened_fm_docs
                    .get(&dk)
                    .is_some_and(|(legs, _)| *legs == wp_legs)
        });
        if let Some(att) = matching_att {
            let dk = (wp.book_id.clone(), wp.period.clone(), att.doc_ref.clone());
            attested_untokened_docs.insert(dk);
            attested_wp_ids.insert(
                (
                    wp.book_id.clone(),
                    wp.period.clone(),
                    wp.token.as_str().to_string(),
                    wp.idempotency_key.clone(),
                ),
                att.clone(),
            );
        }
    }

    // 5b. Evaluate every ReviewedWorkpaper deterministically.
    let mut proposal_links_by_wp: BTreeMap<WorkpaperKey, Vec<DocKey>> = BTreeMap::new();
    let mut proposal_count_by_doc: BTreeMap<DocKey, usize> = BTreeMap::new();

    for (wp_key, wp) in &wp_by_key {
        let wp_legs = fold_posting_legs(&wp.legs);
        let wp_gross = gross_debit_volume(&wp_legs);
        let attached_docs = docs_for_wp.get(wp_key).cloned().unwrap_or_default();

        if attached_docs.is_empty() {
            let wp_id = (
                wp.book_id.clone(),
                wp.period.clone(),
                wp.token.as_str().to_string(),
                wp.idempotency_key.clone(),
            );
            if let Some(att) = attested_wp_ids.get(&wp_id) {
                let doc_key = (wp.book_id.clone(), wp.period.clone(), att.doc_ref.clone());
                let (sap_legs, rev_links) =
                    untokened_fm_docs.get(&doc_key).cloned().unwrap_or_default();
                let sap_gross = gross_debit_volume(&sap_legs);
                items.push(build_item(
                    &wp.book_id,
                    &wp.period,
                    Some(wp.token.as_str().to_string()),
                    Some(wp),
                    MatchState::MatchedByAttestation,
                    vec![att.doc_ref.clone()],
                    rev_links,
                    wp_legs,
                    sap_legs,
                    wp_gross,
                    sap_gross,
                    Some(att.clone()),
                ));
            } else {
                // Candidate untokened FM-doc-type documents not already claimed by any attestation.
                let candidate_docs: Vec<(String, String, String)> = untokened_fm_docs
                    .iter()
                    .filter(|(k, (legs, _))| {
                        k.0 == wp.book_id
                            && k.1 == wp.period
                            && !attested_untokened_docs.contains(*k)
                            && *legs == wp_legs
                    })
                    .map(|(k, _)| k.clone())
                    .collect();

                // Emit advisory Proposals (NEVER auto-confirm!).
                for dk in &candidate_docs {
                    *proposal_count_by_doc.entry(dk.clone()).or_insert(0) += 1;
                    proposal_links_by_wp
                        .entry(wp_id.clone())
                        .or_default()
                        .push(dk.clone());
                    proposals.push(Proposal {
                        book_id: wp.book_id.clone(),
                        period: wp.period.clone(),
                        doc_ref: dk.2.clone(),
                        candidate_token: wp.token.clone(),
                        workpaper_idempotency_key: wp.idempotency_key.clone(),
                        workpaper_digest: wp.workpaper_digest,
                        legs_by_account: wp_legs.clone(),
                    });
                }
                items.push(build_item(
                    &wp.book_id,
                    &wp.period,
                    Some(wp.token.as_str().to_string()),
                    Some(wp),
                    MatchState::Unposted,
                    Vec::new(),
                    Vec::new(),
                    wp_legs,
                    BTreeMap::new(),
                    wp_gross,
                    0,
                    None,
                ));
            }
            continue;
        }

        // Fold only the lines belonging to W's token inside each attached doc, preserving reversals.
        let mut active_doc_refs: Vec<String> = Vec::new();
        let mut all_doc_refs: BTreeSet<String> = BTreeSet::new();
        let mut reversal_links: Vec<ReversalLink> = Vec::new();
        let mut sap_legs: BTreeMap<String, i128> = BTreeMap::new();
        let mut any_non_fm_doc_type = false;

        for doc_key in &attached_docs {
            all_doc_refs.insert(doc_key.2.clone());
            if let Some(group) = docs.get(doc_key)
                && group.lines.iter().any(|l| {
                    l.token.as_deref().map(str::trim) == Some(wp.token.as_str())
                        && l.doc_type != profile.fm_doc_type
                })
            {
                any_non_fm_doc_type = true;
            }
            let (doc_net, doc_revs, is_active) = fold_doc_with_reversals(
                doc_key,
                Some(wp.token.as_str()),
                &docs,
                &reversals_by_orig,
            );
            for rev in &doc_revs {
                all_doc_refs.insert(rev.reversal_doc_ref.clone());
            }
            reversal_links.extend(doc_revs);
            if is_active {
                active_doc_refs.push(doc_key.2.clone());
                merge_signed_maps(&mut sap_legs, &doc_net);
            }
        }
        sap_legs.retain(|_, v| *v != 0);

        let sap_gross = gross_debit_volume(&sap_legs);
        let state = classify_tokened_workpaper(
            any_non_fm_doc_type,
            &active_doc_refs,
            &reversal_links,
            &wp_legs,
            &sap_legs,
        );

        items.push(build_item(
            &wp.book_id,
            &wp.period,
            Some(wp.token.as_str().to_string()),
            Some(wp),
            state,
            all_doc_refs.into_iter().collect(),
            reversal_links,
            wp_legs,
            sap_legs,
            wp_gross,
            sap_gross,
            None,
        ));
    }

    // Only 1-to-1 unambiguous (workpaper <-> untokened doc) proposals enter `proposed_minor`,
    // preventing one untokened SAP document from ever being double-attributed to two Workpapers.
    let unambiguous_proposed_wps: BTreeSet<(String, String, String, String)> = proposal_links_by_wp
        .into_iter()
        .filter(|(_, dks)| dks.len() == 1 && proposal_count_by_doc.get(&dks[0]).copied() == Some(1))
        .map(|(wp_id, _)| wp_id)
        .collect();

    // 6. Emit ForeignToken items (tokens on SAP lines not belonging to any Workpaper in this book/period).
    for ((book_id, period, tok), doc_keys) in foreign_token_docs {
        let mut all_doc_refs: BTreeSet<String> = BTreeSet::new();
        let mut reversal_links: Vec<ReversalLink> = Vec::new();
        let mut sap_legs: BTreeMap<String, i128> = BTreeMap::new();
        for dk in &doc_keys {
            all_doc_refs.insert(dk.2.clone());
            let (doc_net, doc_revs, is_active) =
                fold_doc_with_reversals(dk, Some(tok.as_str()), &docs, &reversals_by_orig);
            for rev in &doc_revs {
                all_doc_refs.insert(rev.reversal_doc_ref.clone());
            }
            reversal_links.extend(doc_revs);
            if is_active {
                merge_signed_maps(&mut sap_legs, &doc_net);
            }
        }
        sap_legs.retain(|_, v| *v != 0);
        let sap_gross = gross_debit_volume(&sap_legs);
        items.push(build_item(
            &book_id,
            &period,
            Some(tok),
            None,
            MatchState::ForeignToken,
            all_doc_refs.into_iter().collect(),
            reversal_links,
            BTreeMap::new(),
            sap_legs,
            0,
            sap_gross,
            None,
        ));
    }

    // 7. Emit DocTypeWithoutToken items for every unattested FM-doc-type document lacking a token.
    for (doc_key, (sap_legs, rev_links)) in untokened_fm_docs {
        if attested_untokened_docs.contains(&doc_key) {
            continue;
        }
        let mut doc_refs = vec![doc_key.2.clone()];
        for rev in &rev_links {
            doc_refs.push(rev.reversal_doc_ref.clone());
        }
        doc_refs.sort();
        doc_refs.dedup();
        let sap_gross = gross_debit_volume(&sap_legs);
        items.push(build_item(
            &doc_key.0,
            &doc_key.1,
            None,
            None,
            MatchState::DocTypeWithoutToken,
            doc_refs,
            rev_links,
            BTreeMap::new(),
            sap_legs,
            0,
            sap_gross,
            None,
        ));
    }

    // 8. Aggregate state counts and exact per-account Identity I2 bridge (checked integer arithmetic).
    let mut by_state: BTreeMap<MatchState, usize> = BTreeMap::new();
    for item in &items {
        *by_state.entry(item.state).or_insert(0) += 1;
    }

    let mut i2_by_account: BTreeMap<String, AccountI2> = BTreeMap::new();
    let mut i2_overflowed = false;
    for item in &items {
        let Some(ref wp_idem) = item.workpaper_idempotency_key else {
            continue;
        };
        let is_proposed_unposted = item.state == MatchState::Unposted
            && item.token.as_ref().is_some_and(|t| {
                unambiguous_proposed_wps.contains(&(
                    item.book_id.clone(),
                    item.period.clone(),
                    t.clone(),
                    wp_idem.clone(),
                ))
            });

        let accounts: BTreeSet<&String> = item
            .workpaper_by_account
            .keys()
            .chain(item.sap_by_account.keys())
            .collect();
        for acct in accounts {
            let wp_amt = *item.workpaper_by_account.get(acct).unwrap_or(&0);
            let sap_amt = *item.sap_by_account.get(acct).unwrap_or(&0);
            let Some(res_amt) = wp_amt.checked_sub(sap_amt) else {
                i2_overflowed = true;
                continue;
            };
            let row = i2_by_account.entry(acct.clone()).or_default();
            match row.reviewed_minor.checked_add(wp_amt) {
                Some(v) => row.reviewed_minor = v,
                None => i2_overflowed = true,
            }
            match item.state {
                MatchState::Matched | MatchState::MatchedByAttestation => {
                    match row.matched_minor.checked_add(sap_amt) {
                        Some(v) => row.matched_minor = v,
                        None => i2_overflowed = true,
                    }
                }
                MatchState::Unposted if is_proposed_unposted => {
                    match row.proposed_minor.checked_add(wp_amt) {
                        Some(v) => row.proposed_minor = v,
                        None => i2_overflowed = true,
                    }
                }
                _ => {
                    match row.sap_exception_posted_minor.checked_add(sap_amt) {
                        Some(v) => row.sap_exception_posted_minor = v,
                        None => i2_overflowed = true,
                    }
                    match row.unmatched_residual_minor.checked_add(res_amt) {
                        Some(v) => row.unmatched_residual_minor = v,
                        None => i2_overflowed = true,
                    }
                }
            }
        }
    }

    let i2_accounting_identity_holds =
        !i2_overflowed && i2_by_account.values().all(AccountI2::identity_holds);
    let no_open_exceptions = items.iter().all(|item| {
        matches!(
            item.state,
            MatchState::Matched | MatchState::MatchedByAttestation
        )
    });
    let i2_closed = i2_accounting_identity_holds && no_open_exceptions;
    let mut encoded_rows = Vec::new();
    append_extract_rows(&mut encoded_rows, sap_lines);

    Ok(MatchReport {
        workpaper_count: wp_by_key.len(),
        sap_line_count: sap_lines.len(),
        items,
        proposals,
        by_state,
        i2_by_account,
        i2_accounting_identity_holds,
        i2_closed,
        extract_rows_digest: blake3_hash(&encoded_rows),
    })
}

struct DocGroup<'a> {
    book_id: String,
    period: String,
    doc_ref: String,
    lines: Vec<&'a SapLine>,
}

fn line_matches_token_filter(line: &SapLine, target_token: Option<&str>) -> bool {
    let norm = line
        .token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    norm == target_token
}

fn fold_doc_with_reversals(
    doc_key: &(String, String, String),
    target_token: Option<&str>,
    docs: &BTreeMap<(String, String, String), DocGroup<'_>>,
    reversals_by_orig: &BTreeMap<(String, String, String), Vec<String>>,
) -> (BTreeMap<String, i128>, Vec<ReversalLink>, bool) {
    let mut net: BTreeMap<String, i128> = BTreeMap::new();
    let mut orig_distinct_tokens = BTreeSet::new();
    if let Some(group) = docs.get(doc_key) {
        for line in &group.lines {
            orig_distinct_tokens.insert(
                line.token
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty()),
            );
            if line_matches_token_filter(line, target_token) {
                *net.entry(line.account.clone()).or_insert(0) += line.signed_minor;
            }
        }
    }
    let orig_single_token = orig_distinct_tokens.len() <= 1;
    let mut rev_links = Vec::new();
    if let Some(revs) = reversals_by_orig.get(doc_key) {
        for rev_ref in revs {
            let rev_key = (doc_key.0.clone(), doc_key.1.clone(), rev_ref.clone());
            if let Some(rev_group) = docs.get(&rev_key) {
                let rev_has_target_token = target_token.is_some()
                    && rev_group
                        .lines
                        .iter()
                        .any(|l| line_matches_token_filter(l, target_token));
                let rev_has_no_tokens = rev_group
                    .lines
                    .iter()
                    .all(|l| l.token.as_deref().map(str::trim).is_none_or(str::is_empty));
                for line in &rev_group.lines {
                    let apply = if rev_has_target_token {
                        line_matches_token_filter(line, target_token)
                    } else if rev_has_no_tokens && orig_single_token {
                        true
                    } else if target_token.is_none() {
                        line_matches_token_filter(line, None)
                    } else {
                        false
                    };
                    if apply {
                        *net.entry(line.account.clone()).or_insert(0) += line.signed_minor;
                    }
                }
            }
            let fully_cancelled = net.values().all(|v| *v == 0);
            rev_links.push(ReversalLink {
                original_doc_ref: doc_key.2.clone(),
                reversal_doc_ref: rev_ref.clone(),
                fully_cancelled,
            });
        }
    }
    net.retain(|_, v| *v != 0);
    let is_active = !(rev_links.iter().any(|r| r.fully_cancelled) && net.is_empty());
    (net, rev_links, is_active)
}

fn classify_tokened_workpaper(
    any_non_fm_doc_type: bool,
    active_doc_refs: &[String],
    reversal_links: &[ReversalLink],
    wp_legs: &BTreeMap<String, i128>,
    sap_legs: &BTreeMap<String, i128>,
) -> MatchState {
    if any_non_fm_doc_type {
        return MatchState::TokenWithoutDocType;
    }
    if active_doc_refs.is_empty() && !reversal_links.is_empty() {
        return MatchState::Reversed;
    }
    if active_doc_refs.len() > 1 {
        return MatchState::Duplicate;
    }
    if sap_legs == wp_legs {
        return MatchState::Matched;
    }
    if !sap_legs.is_empty()
        && sap_legs.len() < wp_legs.len()
        && sap_legs.keys().all(|k| wp_legs.contains_key(k))
    {
        return MatchState::Partial;
    }
    let wp_abs_sum: i128 = wp_legs.values().map(|v| v.abs()).sum();
    let sap_abs_sum: i128 = sap_legs.values().map(|v| v.abs()).sum();
    let is_multiplied_duplicate = sap_abs_sum > wp_abs_sum
        && !wp_legs.is_empty()
        && wp_legs.iter().all(|(acct, wp_v)| {
            sap_legs.get(acct).is_some_and(|sap_v| {
                *wp_v != 0 && sap_v.signum() == wp_v.signum() && sap_v.abs() >= 2 * wp_v.abs()
            })
        });
    if is_multiplied_duplicate {
        return MatchState::Duplicate;
    }
    MatchState::AmountDiffers
}

#[allow(clippy::too_many_arguments)]
fn build_item(
    book_id: &str,
    period: &str,
    token: Option<String>,
    workpaper: Option<&ReviewedWorkpaper>,
    state: MatchState,
    doc_refs: Vec<String>,
    reversal_links: Vec<ReversalLink>,
    workpaper_by_account: BTreeMap<String, i128>,
    sap_by_account: BTreeMap<String, i128>,
    workpaper_minor: i128,
    sap_minor: i128,
    attestation: Option<ManualMatchAttestation>,
) -> MatchItem {
    let mut residual_by_account = BTreeMap::new();
    let accounts: BTreeSet<&String> = workpaper_by_account
        .keys()
        .chain(sap_by_account.keys())
        .collect();
    for acct in accounts {
        let wp_v = *workpaper_by_account.get(acct).unwrap_or(&0);
        let sap_v = *sap_by_account.get(acct).unwrap_or(&0);
        let res = wp_v.saturating_sub(sap_v);
        if res != 0 {
            residual_by_account.insert(acct.clone(), res);
        }
    }
    MatchItem {
        book_id: book_id.to_string(),
        period: period.to_string(),
        token,
        workpaper_idempotency_key: workpaper.map(|wp| wp.idempotency_key.clone()),
        workpaper_digest: workpaper.map(|wp| wp.workpaper_digest),
        state,
        doc_refs,
        reversal_links,
        workpaper_by_account,
        sap_by_account,
        residual_by_account,
        workpaper_minor,
        sap_minor,
        residual_minor: workpaper_minor.saturating_sub(sap_minor),
        attestation,
    }
}

fn fold_posting_legs(legs: &[PostingLeg]) -> BTreeMap<String, i128> {
    let mut folded = BTreeMap::new();
    for leg in legs {
        *folded.entry(leg.account.clone()).or_insert(0) += leg.signed_minor;
    }
    folded.retain(|_, v| *v != 0);
    folded
}

fn merge_signed_maps(dst: &mut BTreeMap<String, i128>, src: &BTreeMap<String, i128>) {
    for (acct, val) in src {
        *dst.entry(acct.clone()).or_insert(0) += *val;
    }
}

fn gross_debit_volume(legs: &BTreeMap<String, i128>) -> i128 {
    legs.values().filter(|v| **v > 0).copied().sum()
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::token::{TokenRegistry, derive_token, issue_token};

    const SYN_BOOK: &str = "BK-SYN-USD-IFRS";
    const SYN_CO: &str = "SYN1";
    const SYN_PERIOD: &str = "2027-P03";
    const FM_DOC_TYPE: &str = "ZFM";

    fn syn_profile() -> SiteExtractProfile {
        SiteExtractProfile::new("XBLNR", FM_DOC_TYPE).expect("valid synthetic profile")
    }

    fn syn_workpaper(
        reg: &mut TokenRegistry,
        step: &str,
        digest_byte: u8,
        legs: Vec<PostingLeg>,
    ) -> ReviewedWorkpaper {
        let key = format!("fmine1:{SYN_BOOK}:{step}:SYN:{SYN_PERIOD}:g0");
        let digest = [digest_byte; 32];
        let token = issue_token(SYN_BOOK, &key, digest, reg).expect("issue synthetic token");
        ReviewedWorkpaper {
            book_id: SYN_BOOK.to_string(),
            period: SYN_PERIOD.to_string(),
            idempotency_key: key,
            workpaper_digest: digest,
            token,
            legs,
        }
    }

    fn syn_sap_doc(
        doc_ref: &str,
        doc_type: &str,
        token: Option<&str>,
        legs: &[(&str, i128)],
        reversed_doc_ref: Option<&str>,
    ) -> Vec<SapLine> {
        let profile = syn_profile();
        legs.iter()
            .map(|(acct, amt)| {
                SapLine::from_raw_extract(
                    RawSapExtractRow {
                        book_id: SYN_BOOK.to_string(),
                        company_code: SYN_CO.to_string(),
                        period: SYN_PERIOD.to_string(),
                        doc_ref: doc_ref.to_string(),
                        doc_type: doc_type.to_string(),
                        token_field: token.map(str::to_string),
                        account: (*acct).to_string(),
                        signed_minor: *amt,
                        reversed_doc_ref: reversed_doc_ref.map(str::to_string),
                        sap_user_name: Some("SYNTHETIC_USER_DROP_ME".to_string()),
                    },
                    &profile,
                )
            })
            .collect()
    }

    /// SYNTHETIC worked example (book BK-SYN-USD-IFRS, company code SYN1, period 2027-P03; bd-l7mc.2).
    #[test]
    fn test_worked_example_2027_p03_known_answers() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();

        // W1, NRV write-down: Dr 6100 / Cr 1410, 1,250,000.00 (125,000,000 minor units).
        let w1 = syn_workpaper(
            &mut reg,
            "nrv",
            0x11,
            vec![
                PostingLeg::debit("6100", 125_000_000),
                PostingLeg::credit("1410", 125_000_000),
            ],
        );
        // W2, ARO accretion: Dr 7200 / Cr 2610, 84,300.00 (8,430,000 minor units).
        let w2 = syn_workpaper(
            &mut reg,
            "aro",
            0x22,
            vec![
                PostingLeg::debit("7200", 8_430_000),
                PostingLeg::credit("2610", 8_430_000),
            ],
        );
        // W3, survey true-up: Dr 1410 / Cr 5100, 412,000.00 (41,200,000 minor units).
        let w3 = syn_workpaper(
            &mut reg,
            "survey",
            0x33,
            vec![
                PostingLeg::debit("1410", 41_200_000),
                PostingLeg::credit("5100", 41_200_000),
            ],
        );

        let mut sap_lines = Vec::new();
        // Doc 100045 posts W1 with its token -> Matched.
        sap_lines.extend(syn_sap_doc(
            "100045",
            FM_DOC_TYPE,
            Some(w1.token.as_str()),
            &[("6100", 125_000_000), ("1410", -125_000_000)],
            None,
        ));
        // Doc 100051 posts W2 at 84,000.00 with its token -> AmountDiffers, -30,000 minor units on 2610.
        sap_lines.extend(syn_sap_doc(
            "100051",
            FM_DOC_TYPE,
            Some(w2.token.as_str()),
            &[("7200", 8_400_000), ("2610", -8_400_000)],
            None,
        ));
        // Doc 100063 posts W3's legs under FM doc type with an empty token -> DocTypeWithoutToken + Proposal.
        sap_lines.extend(syn_sap_doc(
            "100063",
            FM_DOC_TYPE,
            Some(""),
            &[("1410", 41_200_000), ("5100", -41_200_000)],
            None,
        ));

        let report =
            match_period(&profile, &[w1.clone(), w2.clone(), w3.clone()], &sap_lines).unwrap();

        let r1 = report.item_for_token(w1.token.as_str()).expect("W1 item");
        assert_eq!(r1.state, MatchState::Matched);
        assert_eq!(r1.doc_refs, vec!["100045"]);
        assert_eq!(r1.residual_minor, 0);

        let r2 = report.item_for_token(w2.token.as_str()).expect("W2 item");
        assert_eq!(r2.state, MatchState::AmountDiffers);
        assert_eq!(r2.doc_refs, vec!["100051"]);
        assert_eq!(r2.workpaper_by_account.get("2610"), Some(&-8_430_000));
        assert_eq!(r2.sap_by_account.get("2610"), Some(&-8_400_000));
        assert_eq!(
            r2.residual_by_account.get("2610"),
            Some(&-30_000),
            "W2 must report exact -30,000 minor units (-300.00) on account 2610"
        );

        let r3 = report.item_for_token(w3.token.as_str()).expect("W3 item");
        assert_eq!(r3.state, MatchState::Unposted);

        let untokened = report
            .items
            .iter()
            .find(|i| i.state == MatchState::DocTypeWithoutToken)
            .expect("Doc 100063 DocTypeWithoutToken item");
        assert_eq!(untokened.doc_refs, vec!["100063"]);

        assert_eq!(report.proposals.len(), 1);
        assert_eq!(report.proposals[0].doc_ref, "100063");
        assert_eq!(report.proposals[0].candidate_token, w3.token);

        // Identity I2 on account 1410: -83,800,000 = -125,000,000 + 41,200,000.
        let i2_1410 = report.i2_by_account.get("1410").expect("1410 I2 row");
        assert_eq!(i2_1410.reviewed_minor, -83_800_000);
        assert_eq!(i2_1410.matched_minor, -125_000_000);
        assert_eq!(i2_1410.proposed_minor, 41_200_000);
        assert_eq!(
            i2_1410.matched_minor + i2_1410.proposed_minor,
            i2_1410.reviewed_minor
        );
        assert!(i2_1410.identity_holds());
        assert!(report.i2_accounting_identity_holds);
        assert!(
            !report.i2_closed,
            "worked example has open exceptions (W2 AmountDiffers, W3 unattested Proposal)"
        );

        let logs = report.debug_log_lines();
        assert_eq!(logs.len(), report.items.len() + 1);
        assert!(logs.last().unwrap().contains("\"workpapers\":3"));
        assert!(logs.last().unwrap().contains("\"sap_lines\":6"));
        assert!(logs.last().unwrap().contains("\"i2_closed\":false"));
        for line in &logs {
            assert!(
                !line.contains("SYNTHETIC_USER_DROP_ME"),
                "personal SAP user fields must never leak into logs"
            );
        }
    }

    /// SYNTHETIC fixture: Matched state.
    #[test]
    fn test_state_matched() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let wp = syn_workpaper(
            &mut reg,
            "nrv",
            0x01,
            vec![
                PostingLeg::debit("6100", 500_000),
                PostingLeg::credit("1410", 500_000),
            ],
        );
        let sap = syn_sap_doc(
            "200001",
            FM_DOC_TYPE,
            Some(wp.token.as_str()),
            &[("6100", 500_000), ("1410", -500_000)],
            None,
        );
        let report = match_period(&profile, std::slice::from_ref(&wp), &sap).unwrap();
        assert_eq!(
            report.item_for_token(wp.token.as_str()).unwrap().state,
            MatchState::Matched
        );
        assert!(report.i2_closed);
        let replayed = match_period(&profile, &[wp.clone(), wp], &sap).unwrap();
        assert_eq!(
            replayed.items.len(),
            1,
            "one SAP posting matches one Workpaper"
        );
        assert_eq!(replayed.i2_by_account["6100"].matched_minor, 500_000);
        assert_eq!(replayed, report);
    }

    #[test]
    fn test_conflicting_workpaper_identities_refuse_before_reconciliation() {
        let profile = syn_profile();
        let wp = syn_workpaper(
            &mut TokenRegistry::new(),
            "nrv",
            0x01,
            vec![
                PostingLeg::debit("6100", 100),
                PostingLeg::credit("1410", 100),
            ],
        );
        let mut changed_bytes = wp.clone();
        changed_bytes.workpaper_digest = [0x02; 32];
        changed_bytes.token = derive_token(
            &changed_bytes.idempotency_key,
            &changed_bytes.workpaper_digest,
        );
        let mut changed_legs = wp.clone();
        changed_legs.legs[0].signed_minor += 1;
        let mut same_token = wp.clone();
        same_token.idempotency_key.push_str(":other");

        for (conflict, code) in [
            (changed_bytes, "FMINE-REF-505"),
            (changed_legs, "FMINE-REF-505"),
            (same_token, "FMINE-REF-104"),
        ] {
            for workpapers in [[wp.clone(), conflict.clone()], [conflict, wp.clone()]] {
                let refusal = match_period(&profile, &workpapers, &[]).unwrap_err();
                assert_eq!(refusal.code, code);
            }
        }
        let other_book = ReviewedWorkpaper {
            book_id: "BK-SYN-SECOND".into(),
            ..wp.clone()
        };
        let report = match_period(&profile, &[wp, other_book], &[]).unwrap();
        assert_eq!(report.workpaper_count, 2);
        assert_eq!(report.by_state.get(&MatchState::Unposted), Some(&2));
    }

    /// SYNTHETIC fixture: AmountDiffers state.
    #[test]
    fn test_state_amount_differs() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let wp = syn_workpaper(
            &mut reg,
            "aro",
            0x02,
            vec![
                PostingLeg::debit("7200", 8_430_000),
                PostingLeg::credit("2610", 8_430_000),
            ],
        );
        let sap = syn_sap_doc(
            "200002",
            FM_DOC_TYPE,
            Some(wp.token.as_str()),
            &[("7200", 8_400_000), ("2610", -8_400_000)],
            None,
        );
        let report = match_period(&profile, std::slice::from_ref(&wp), &sap).unwrap();
        let item = report.item_for_token(wp.token.as_str()).unwrap();
        assert_eq!(item.state, MatchState::AmountDiffers);
        assert_eq!(item.workpaper_minor, 8_430_000);
        assert_eq!(item.sap_minor, 8_400_000);
        assert_eq!(item.residual_by_account.get("2610"), Some(&-30_000));
        assert!(!report.i2_closed);
    }

    /// SYNTHETIC fixture: Partial state (only a subset of Workpaper legs posted).
    #[test]
    fn test_state_partial() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let wp = syn_workpaper(
            &mut reg,
            "cost",
            0x03,
            vec![
                PostingLeg::debit("6100", 300_000),
                PostingLeg::debit("6200", 200_000),
                PostingLeg::credit("1410", 500_000),
            ],
        );
        let sap = syn_sap_doc(
            "200003",
            FM_DOC_TYPE,
            Some(wp.token.as_str()),
            &[("6100", 300_000), ("1410", -300_000)],
            None,
        );
        let report = match_period(&profile, std::slice::from_ref(&wp), &sap).unwrap();
        let item = report.item_for_token(wp.token.as_str()).unwrap();
        assert_eq!(item.state, MatchState::Partial);
        assert_eq!(item.residual_by_account.get("6200"), Some(&200_000));
        assert!(!report.i2_closed);
    }

    /// SYNTHETIC fixture: Duplicate state (posted amount exceeds Workpaper via duplicate posting).
    #[test]
    fn test_state_duplicate() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let wp = syn_workpaper(
            &mut reg,
            "nrv",
            0x04,
            vec![
                PostingLeg::debit("6100", 1_000_000),
                PostingLeg::credit("1410", 1_000_000),
            ],
        );
        let mut sap = syn_sap_doc(
            "200004A",
            FM_DOC_TYPE,
            Some(wp.token.as_str()),
            &[("6100", 1_000_000), ("1410", -1_000_000)],
            None,
        );
        sap.extend(syn_sap_doc(
            "200004B",
            FM_DOC_TYPE,
            Some(wp.token.as_str()),
            &[("6100", 1_000_000), ("1410", -1_000_000)],
            None,
        ));
        let report = match_period(&profile, std::slice::from_ref(&wp), &sap).unwrap();
        let item = report.item_for_token(wp.token.as_str()).unwrap();
        assert_eq!(item.state, MatchState::Duplicate);
        assert_eq!(item.sap_minor, 2_000_000);
        assert_eq!(item.doc_refs, vec!["200004A", "200004B"]);
        assert!(!report.i2_closed);
    }

    /// SYNTHETIC fixture: Reversed state (reversal document joined via `reversed_doc_ref`).
    /// Mutation control: ignoring `reversed_doc_ref` must fail this test.
    #[test]
    fn test_state_reversed() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let wp = syn_workpaper(
            &mut reg,
            "nrv",
            0x05,
            vec![
                PostingLeg::debit("6100", 750_000),
                PostingLeg::credit("1410", 750_000),
            ],
        );
        let mut sap = syn_sap_doc(
            "200005",
            FM_DOC_TYPE,
            Some(wp.token.as_str()),
            &[("6100", 750_000), ("1410", -750_000)],
            None,
        );
        // Reversal doc points back to 200005 via reversed_doc_ref (with no token repeated).
        sap.extend(syn_sap_doc(
            "200006",
            "AB",
            None,
            &[("6100", -750_000), ("1410", 750_000)],
            Some("200005"),
        ));
        let report = match_period(&profile, std::slice::from_ref(&wp), &sap).unwrap();
        let item = report.item_for_token(wp.token.as_str()).unwrap();
        assert_eq!(item.state, MatchState::Reversed);
        assert_eq!(item.reversal_links.len(), 1);
        assert_eq!(item.reversal_links[0].original_doc_ref, "200005");
        assert_eq!(item.reversal_links[0].reversal_doc_ref, "200006");
        assert!(item.reversal_links[0].fully_cancelled);
        assert_eq!(item.sap_minor, 0);
        assert!(!report.i2_closed);

        // One leg naming the original suffices. A directly supplied empty
        // reference encodes identically to an absent reference in v2.
        sap.last_mut().unwrap().reversed_doc_ref = None;
        let absent = match_period(&profile, std::slice::from_ref(&wp), &sap).unwrap();
        assert_eq!(absent.items, report.items);
        sap.last_mut().unwrap().reversed_doc_ref = Some(String::new());
        let blank = match_period(&profile, std::slice::from_ref(&wp), &sap).unwrap();
        assert_eq!(blank.extract_rows_digest, absent.extract_rows_digest);
        assert_eq!(blank, absent);
    }

    /// SYNTHETIC fixture: Unposted state (nothing posted by cut-off).
    #[test]
    fn test_state_unposted() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let wp = syn_workpaper(
            &mut reg,
            "royalty",
            0x06,
            vec![
                PostingLeg::debit("6300", 900_000),
                PostingLeg::credit("2200", 900_000),
            ],
        );
        let report = match_period(&profile, std::slice::from_ref(&wp), &[]).unwrap();
        let item = report.item_for_token(wp.token.as_str()).unwrap();
        assert_eq!(item.state, MatchState::Unposted);
        assert!(report.proposals.is_empty());
        assert_eq!(item.residual_minor, 900_000);
        assert!(!report.i2_closed);
    }

    /// SYNTHETIC fixture: ForeignToken state (token from another book or never issued).
    #[test]
    fn test_state_foreign_token() {
        let profile = syn_profile();
        let foreign_tok = derive_token("fmine1:BK-OTHER-BOOK:nrv:OTH:2027-P03:g0", &[0xFF; 32]);
        let sap = syn_sap_doc(
            "200007",
            FM_DOC_TYPE,
            Some(foreign_tok.as_str()),
            &[("6100", 100_000), ("1410", -100_000)],
            None,
        );
        let report = match_period(&profile, &[], &sap).unwrap();
        let item = report
            .item_for_token(foreign_tok.as_str())
            .expect("foreign token item");
        assert_eq!(item.state, MatchState::ForeignToken);
        assert_eq!(item.sap_minor, 100_000);
        assert!(!report.i2_closed);
    }

    /// SYNTHETIC fixture: DocTypeWithoutToken state (FM doc type posted with blank token).
    #[test]
    fn test_state_doctype_without_token() {
        let profile = syn_profile();
        let sap = syn_sap_doc(
            "200008",
            FM_DOC_TYPE,
            None,
            &[("1410", 250_000), ("5100", -250_000)],
            None,
        );
        let report = match_period(&profile, &[], &sap).unwrap();
        assert_eq!(report.items.len(), 1);
        assert_eq!(report.items[0].state, MatchState::DocTypeWithoutToken);
        assert_eq!(report.items[0].token, None);
        assert_eq!(report.items[0].doc_refs, vec!["200008"]);
        assert!(!report.i2_closed);
    }

    /// SYNTHETIC fixture: TokenWithoutDocType state (valid FM token posted under wrong SAP doc type).
    #[test]
    fn test_state_token_without_doctype() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let wp = syn_workpaper(
            &mut reg,
            "mtm",
            0x09,
            vec![
                PostingLeg::debit("7300", 600_000),
                PostingLeg::credit("2500", 600_000),
            ],
        );
        let sap = syn_sap_doc(
            "200009",
            "SA",
            Some(wp.token.as_str()),
            &[("7300", 600_000), ("2500", -600_000)],
            None,
        );
        let report = match_period(&profile, std::slice::from_ref(&wp), &sap).unwrap();
        let item = report.item_for_token(wp.token.as_str()).unwrap();
        assert_eq!(item.state, MatchState::TokenWithoutDocType);
        assert_eq!(item.sap_minor, 600_000);
        assert!(!report.i2_closed);
    }

    /// SYNTHETIC fixture: a Proposal NEVER auto-confirms; explicit person attestation transitions it
    /// to `MatchedByAttestation`.
    #[test]
    fn test_proposal_requires_person_confirmation() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let wp = syn_workpaper(
            &mut reg,
            "survey",
            0x0A,
            vec![
                PostingLeg::debit("1410", 41_200_000),
                PostingLeg::credit("5100", 41_200_000),
            ],
        );
        let sap = syn_sap_doc(
            "100063",
            FM_DOC_TYPE,
            None,
            &[("1410", 41_200_000), ("5100", -41_200_000)],
            None,
        );

        // Without explicit confirmation: stays Unposted + DocTypeWithoutToken + Proposal.
        let unconfirmed = match_period(&profile, std::slice::from_ref(&wp), &sap).unwrap();
        assert_eq!(
            unconfirmed.item_for_token(wp.token.as_str()).unwrap().state,
            MatchState::Unposted
        );
        assert_eq!(unconfirmed.proposals.len(), 1);
        assert!(!unconfirmed.i2_closed);
        let workpaper_replay = [wp.clone(), wp.clone()];
        assert_eq!(
            match_period(&profile, &workpaper_replay, &sap).unwrap(),
            unconfirmed
        );

        // Wrong digest attestation is ignored (fail closed).
        let wrong_digest_att = ManualMatchAttestation {
            book_id: SYN_BOOK.to_string(),
            period: SYN_PERIOD.to_string(),
            doc_ref: "100063".to_string(),
            token: wp.token.clone(),
            workpaper_digest: [0xEE; 32],
            attestor_role: "role:controller-syn1".to_string(),
            attested_at_epoch_ns: 1_800_000_000_000_000_000,
        };
        let rejected = match_period_with_attestations(
            &profile,
            std::slice::from_ref(&wp),
            &sap,
            &[wrong_digest_att],
        )
        .unwrap();
        assert_eq!(
            rejected.item_for_token(wp.token.as_str()).unwrap().state,
            MatchState::Unposted
        );

        // Explicit person confirmation matching token + doc_ref + workpaper_digest closes to MatchedByAttestation.
        let valid_att = ManualMatchAttestation {
            book_id: SYN_BOOK.to_string(),
            period: SYN_PERIOD.to_string(),
            doc_ref: "100063".to_string(),
            token: wp.token.clone(),
            workpaper_digest: wp.workpaper_digest,
            attestor_role: "role:controller-syn1".to_string(),
            attested_at_epoch_ns: 1_800_000_000_000_000_000,
        };
        let confirmed = match_period_with_attestations(
            &profile,
            std::slice::from_ref(&wp),
            &sap,
            std::slice::from_ref(&valid_att),
        )
        .unwrap();
        assert_eq!(
            match_period_with_attestations(&profile, &workpaper_replay, &sap, &[valid_att])
                .unwrap(),
            confirmed
        );
        let item = confirmed.item_for_token(wp.token.as_str()).unwrap();
        assert_eq!(item.state, MatchState::MatchedByAttestation);
        assert_eq!(item.doc_refs, vec!["100063"]);
        assert!(confirmed.proposals.is_empty());
        assert!(confirmed.i2_closed);
    }

    /// Negative test: a stripped token produces DocTypeWithoutToken + Proposal (never auto-confirmed
    /// and never double-counted in I2).
    #[test]
    fn test_stripped_token_never_double_counts() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let wp = syn_workpaper(
            &mut reg,
            "survey",
            0x0B,
            vec![
                PostingLeg::debit("1410", 41_200_000),
                PostingLeg::credit("5100", 41_200_000),
            ],
        );
        let sap = syn_sap_doc(
            "100063",
            FM_DOC_TYPE,
            None,
            &[("1410", 41_200_000), ("5100", -41_200_000)],
            None,
        );
        let report = match_period(&profile, &[wp], &sap).unwrap();
        let i2 = report.i2_by_account.get("1410").unwrap();
        assert_eq!(i2.reviewed_minor, 41_200_000);
        assert_eq!(i2.matched_minor, 0);
        assert_eq!(i2.proposed_minor, 41_200_000);
        assert_eq!(i2.sap_exception_posted_minor, 0);
        assert_eq!(i2.unmatched_residual_minor, 0);
        assert!(i2.identity_holds());
    }

    /// Negative test: the same token posted on two distinct SAP documents is always flagged Duplicate.
    #[test]
    fn test_token_on_two_documents_flagged() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let wp = syn_workpaper(
            &mut reg,
            "nrv",
            0x0C,
            vec![
                PostingLeg::debit("6100", 500_000),
                PostingLeg::credit("1410", 500_000),
            ],
        );
        // Even if split across two documents whose sum equals W, reusing one token on two docs is flagged.
        let mut sap = syn_sap_doc(
            "300001",
            FM_DOC_TYPE,
            Some(wp.token.as_str()),
            &[("6100", 250_000), ("1410", -250_000)],
            None,
        );
        sap.extend(syn_sap_doc(
            "300002",
            FM_DOC_TYPE,
            Some(wp.token.as_str()),
            &[("6100", 250_000), ("1410", -250_000)],
            None,
        ));
        let report = match_period(&profile, std::slice::from_ref(&wp), &sap).unwrap();
        let item = report.item_for_token(wp.token.as_str()).unwrap();
        assert_eq!(item.state, MatchState::Duplicate);
        assert_eq!(item.doc_refs, vec!["300001", "300002"]);
        assert!(!report.i2_closed);
    }

    /// Negative test: controller editing an amount (lower OR higher) on a single document is
    /// classified as `AmountDiffers` citing both amounts and exact signed residual.
    #[test]
    fn test_edited_amount_is_amount_differs() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();
        let wp = syn_workpaper(
            &mut reg,
            "aro",
            0x0D,
            vec![
                PostingLeg::debit("7200", 8_430_000),
                PostingLeg::credit("2610", 8_430_000),
            ],
        );

        let sap_lower = syn_sap_doc(
            "400001",
            FM_DOC_TYPE,
            Some(wp.token.as_str()),
            &[("7200", 8_400_000), ("2610", -8_400_000)],
            None,
        );
        let rep_lower = match_period(&profile, std::slice::from_ref(&wp), &sap_lower).unwrap();
        let item_lower = rep_lower.item_for_token(wp.token.as_str()).unwrap();
        assert_eq!(item_lower.state, MatchState::AmountDiffers);
        assert_eq!(item_lower.residual_by_account.get("2610"), Some(&-30_000));

        let sap_higher = syn_sap_doc(
            "400002",
            FM_DOC_TYPE,
            Some(wp.token.as_str()),
            &[("7200", 8_500_000), ("2610", -8_500_000)],
            None,
        );
        let rep_higher = match_period(&profile, std::slice::from_ref(&wp), &sap_higher).unwrap();
        let item_higher = rep_higher.item_for_token(wp.token.as_str()).unwrap();
        assert_eq!(item_higher.state, MatchState::AmountDiffers);
        assert_eq!(item_higher.residual_by_account.get("2610"), Some(&70_000));
    }

    /// Fresh-eyes hardening: ambiguous proposals (one untokened SAP doc matching two identical
    /// Workpapers) emit both advisory Proposals but never double-count into `proposed_minor`, and
    /// compound SAP documents carrying two tokens isolate each token's lines cleanly.
    #[test]
    fn test_fresh_eyes_ambiguous_proposal_compound_doc_and_token_copied_reversal() {
        let profile = syn_profile();
        let mut reg = TokenRegistry::new();

        // 1. Ambiguous proposal: two distinct Workpapers with identical legs, one untokened SAP doc.
        let wa = syn_workpaper(
            &mut reg,
            "prov_a",
            0xA1,
            vec![
                PostingLeg::debit("6100", 100_000),
                PostingLeg::credit("1410", 100_000),
            ],
        );
        let wb = syn_workpaper(
            &mut reg,
            "prov_b",
            0xA2,
            vec![
                PostingLeg::debit("6100", 100_000),
                PostingLeg::credit("1410", 100_000),
            ],
        );
        let single_doc = syn_sap_doc(
            "500001",
            FM_DOC_TYPE,
            None,
            &[("6100", 100_000), ("1410", -100_000)],
            None,
        );
        let ambig = match_period(&profile, &[wa.clone(), wb.clone()], &single_doc).unwrap();
        assert_eq!(ambig.proposals.len(), 2);
        let i2_6100 = ambig.i2_by_account.get("6100").unwrap();
        assert_eq!(
            i2_6100.proposed_minor, 0,
            "single untokened doc matching two Workpapers must not be double-attributed into proposed_minor"
        );
        assert_eq!(i2_6100.unmatched_residual_minor, 200_000);
        assert!(i2_6100.identity_holds());

        // Attesting the second Workpaper (regardless of token sort order) claims doc 500001 cleanly
        // so the remaining Workpaper gets zero stale Proposals and zero double-counted proposed_minor.
        let att_wb = ManualMatchAttestation {
            book_id: SYN_BOOK.to_string(),
            period: SYN_PERIOD.to_string(),
            doc_ref: "500001".to_string(),
            token: wb.token.clone(),
            workpaper_digest: wb.workpaper_digest,
            attestor_role: "role:controller-syn1".to_string(),
            attested_at_epoch_ns: 1_800_000_000_000_000_000,
        };
        let resolved = match_period_with_attestations(
            &profile,
            &[wa.clone(), wb.clone()],
            &single_doc,
            &[att_wb],
        )
        .unwrap();
        assert!(
            resolved.proposals.is_empty(),
            "attested doc 500001 must not remain proposed to another Workpaper"
        );
        assert_eq!(
            resolved.item_for_token(wb.token.as_str()).unwrap().state,
            MatchState::MatchedByAttestation
        );
        assert_eq!(
            resolved.item_for_token(wa.token.as_str()).unwrap().state,
            MatchState::Unposted
        );
        let i2_after = resolved.i2_by_account.get("6100").unwrap();
        assert_eq!(i2_after.matched_minor, 100_000);
        assert_eq!(i2_after.proposed_minor, 0);
        assert_eq!(i2_after.unmatched_residual_minor, 100_000);
        assert!(i2_after.identity_holds());

        // 2. Compound SAP document carrying two distinct FM tokens on different line subsets.
        let w_c1 = syn_workpaper(
            &mut reg,
            "comp1",
            0xB1,
            vec![
                PostingLeg::debit("6100", 300_000),
                PostingLeg::credit("1410", 300_000),
            ],
        );
        let w_c2 = syn_workpaper(
            &mut reg,
            "comp2",
            0xB2,
            vec![
                PostingLeg::debit("7200", 50_000),
                PostingLeg::credit("2610", 50_000),
            ],
        );
        let mut compound_lines = syn_sap_doc(
            "500002",
            FM_DOC_TYPE,
            Some(w_c1.token.as_str()),
            &[("6100", 300_000), ("1410", -300_000)],
            None,
        );
        compound_lines.extend(syn_sap_doc(
            "500002",
            FM_DOC_TYPE,
            Some(w_c2.token.as_str()),
            &[("7200", 50_000), ("2610", -50_000)],
            None,
        ));
        let compound_rep =
            match_period(&profile, &[w_c1.clone(), w_c2.clone()], &compound_lines).unwrap();
        assert_eq!(
            compound_rep
                .item_for_token(w_c1.token.as_str())
                .unwrap()
                .state,
            MatchState::Matched
        );
        assert_eq!(
            compound_rep
                .item_for_token(w_c2.token.as_str())
                .unwrap()
                .state,
            MatchState::Matched
        );
        assert!(compound_rep.i2_closed);

        // 3. Reversal doc with SAP type "AB" that copies the original FM token still classifies as Reversed.
        let w_rev = syn_workpaper(
            &mut reg,
            "rev_copied_tok",
            0xC1,
            vec![
                PostingLeg::debit("6100", 400_000),
                PostingLeg::credit("1410", 400_000),
            ],
        );
        let mut rev_lines = syn_sap_doc(
            "500003",
            FM_DOC_TYPE,
            Some(w_rev.token.as_str()),
            &[("6100", 400_000), ("1410", -400_000)],
            None,
        );
        rev_lines.extend(syn_sap_doc(
            "500004",
            "AB",
            Some(w_rev.token.as_str()),
            &[("6100", -400_000), ("1410", 400_000)],
            Some("500003"),
        ));
        let rev_rep = match_period(&profile, std::slice::from_ref(&w_rev), &rev_lines).unwrap();
        assert_eq!(
            rev_rep.item_for_token(w_rev.token.as_str()).unwrap().state,
            MatchState::Reversed
        );
    }
}
