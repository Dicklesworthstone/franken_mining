//! Merkle folding of FrankenMining ledger slices into bounded FA external-subledger detail
//! batches (`FMT-POST-1`, `BD-217`, `PO-BULL-3`, `FA-ACC-04`, plan §21.3.4, §26.5).
//!
//! Each `(account, side, unit, dimensions)` bucket aggregates contributing ledger slice lines
//! into one detail row whose `source_digest` is the RFC 6962 MMR root (`fmine_ledger::mmr::Mmr`)
//! over those canonical leaf records. Every folded batch obeys all three hard FA wire limits
//! simultaneously (`docs/delivery/INT-FA-001.md` FACT finding #1; FA `external_subledger.rs:38-41`):
//! - `1 <= rows.len() <= 128` (`MAX_DETAIL_ROWS`)
//! - `1 <= summary_legs.len() <= 32` (`MAX_SUMMARY_LEGS`)
//! - `fa_external_detail_wire_bytes <= 8,192` (`MAX_DETAIL_BYTES`, exact byte formula)
//!
//! Overflow splits deterministically by `cost_center`, then by `product`, then by whole balanced
//! movements — never splitting an unbalanced leg and never inserting a plug (`INV-005`).
//!
//! Determinism: Exact

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use fmine_core::codec::{Decoder, Encoder};
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};
use fmine_ledger::mmr::{Mmr, leaf_hash, verify_inclusion};

use crate::trunk_guard::FA_MAX_IDEMPOTENCY_KEY_BYTES;

/// `FMT-POST-1` binary frame tag inside the `FMNE` envelope (§26.5).
pub const FMT_POST_1_TAG: [u8; 4] = *b"POST";
/// `FMT-POST-1` wire format version.
pub const FMT_POST_1_VERSION: u16 = 1;

/// Canonical FA external-subledger detail format header string (31 bytes).
pub const FA_EXTERNAL_SUBLEDGER_FORMAT: &str = "fa:external-subledger-detail:v1";

/// Maximum external detail rows per FA posting batch (plan §21.3.4, FA `external_subledger.rs:38`).
pub const MAX_DETAIL_ROWS: usize = 128;
/// Maximum summary legs per FA posting batch (plan §21.3.4, FA `external_subledger.rs:39`).
pub const MAX_SUMMARY_LEGS: usize = 32;
/// Maximum canonical FA detail payload size in bytes (`8 KiB`, FA `external_subledger.rs:40`).
pub const MAX_DETAIL_BYTES: usize = 8_192;
/// Maximum dimension tags per leg (FA's 8-kind dimension map, §21.3.6).
pub const MAX_DIMENSIONS_PER_LEG: usize = 8;
/// Maximum byte length of FA's external-subledger `feed` identifier.
pub const FA_MAX_FEED_BYTES: usize = 64;
/// Maximum byte length of FA's external-subledger `batch_key` identifier.
pub const FA_MAX_BATCH_KEY_BYTES: usize = 128;

const LEAF_DOMAIN_TAG: &[u8] = b"fmine:post:leaf:v1\0";
const MAX_PROOFS_PER_ROW: usize = 65_536;
const MAX_PROOF_DEPTH: usize = 64;
const MAX_MOVEMENT_ID_BYTES: usize = 128;
const MAX_SPLIT_LABEL_BYTES: usize = 256;
const MAX_UNIT_DECLARATIONS: usize = 64;
// FACT (FA 41363acb, fa-model ids.rs): these are the JSON detail adapter's two dimension IDs.
const FA_ENTITY_DIMENSION: u32 = 1;
const FA_PARTY_DIMENSION: u32 = 12;

/// Accounting posting side matching FA's `Side` tag (`Debit = 0`, `Credit = 1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PostingSide {
    Debit,
    Credit,
}

impl PostingSide {
    #[must_use]
    pub const fn tag(self) -> u8 {
        match self {
            Self::Debit => 0,
            Self::Credit => 1,
        }
    }

    #[must_use]
    pub const fn as_fa_str(self) -> &'static str {
        match self {
            Self::Debit => "debit",
            Self::Credit => "credit",
        }
    }

    fn from_tag(tag: u8) -> Result<Self, Refusal> {
        match tag {
            0 => Ok(Self::Debit),
            1 => Ok(Self::Credit),
            other => Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("unknown PostingSide tag {other}"),
            )),
        }
    }
}

/// Dimension attribute attached to a leg, ordered strictly ascending by `kind_id`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DimensionTag {
    pub kind_id: u32,
    pub key: String,
    pub value: String,
}

/// Canonical aggregation key for a detail row or summary leg.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LegKey {
    pub account: String,
    pub side: PostingSide,
    pub unit: String,
    pub dimensions: Vec<DimensionTag>,
}

/// One individual leg inside an atomic balanced FrankenMining operational movement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLine {
    /// Non-zero digest of the authoritative FrankenMining ledger batch containing this line.
    pub ledger_batch_digest: Digest32,
    /// Deterministic sequence index of this line inside its movement/batch.
    pub line_seq: u32,
    /// Leaf account code (e.g. `"1410"`, `"5100"`).
    pub account: String,
    pub side: PostingSide,
    /// Currency/unit code (e.g. `"USD"`, `"CAD"`); scale declared in `FoldSlotRequest::unit_decimals`.
    pub unit: String,
    /// Strictly positive integer minor-unit amount (`> 0`).
    pub amount_minor: i128,
    /// Dimension tags strictly ascending by `kind_id` (`<= MAX_DIMENSIONS_PER_LEG`).
    pub dimensions: Vec<DimensionTag>,
}

/// One atomic, self-balancing operational movement (must conserve debits == credits per unit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMovement {
    pub movement_id: String,
    /// Primary deterministic overflow split axis (§21.3.4).
    pub cost_center: String,
    /// Secondary deterministic overflow split axis (§21.3.4).
    pub product: String,
    pub lines: Vec<SourceLine>,
}

/// Folding granularity mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldGranularity {
    /// Plan §21.3.4 default: aggregates lines sharing `(account, side, unit, dimensions)` into
    /// one Merkle-rooted detail row per bucket.
    AggregateByBucket,
    /// Preserves one detail row per `(movement, ledger batch, line)` slice while folding into summary
    /// legs by `(account, side, unit, dimensions)` — exercises the 128-row & 8 KiB wire limits
    /// independently of the 32-leg summary cap (`FA-ACC-04`).
    PerMovementSlice,
}

/// Parameters identifying one posting slot to Merkle-fold (`§21.3.4`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldSlotRequest {
    pub book_id: String,
    /// Slot kind: `"extsub"`, `"close"`, `"sale"`, or `"mirror"`.
    pub slot_kind: String,
    pub site_id: String,
    /// Flow family (`"ore"`, `"wip"`, `"fg"`, `"cost"`) or close step.
    pub family_or_step: String,
    /// Accounting period token (e.g. `"2027-03"` or `"2027-P03"`).
    pub period: String,
    /// Supersession generation (`0` for `g0`, increments only via supersession).
    pub generation: u32,
    /// Effective posting date (`YYYY-MM-DD`).
    pub effective_date: String,
    /// External subledger feed identifier (`<= 64` bytes, `[A-Za-z0-9._:/-]`).
    pub feed: String,
    /// Declared decimal scale per currency/unit (e.g. `"USD" => 2`). Never guessed implicitly.
    pub unit_decimals: BTreeMap<String, u8>,
    pub granularity: FoldGranularity,
}

/// One auditor-verifiable RFC 6962 inclusion proof descending from a detail row's `source_digest`
/// MMR root back to one contributing FrankenMining ledger slice line (`PO-BULL-3`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeafInclusionProof {
    pub leaf_index: u64,
    pub tree_size: u64,
    pub ledger_batch_digest: Digest32,
    pub movement_id: String,
    pub line_seq: u32,
    pub amount_minor: i128,
    pub proof_path: Vec<Digest32>,
}

/// One folded detail row targeting FA's `fa:external-subledger-detail:v1` format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailRow {
    /// Non-zero RFC 6962 MMR root over the contributing leaf records for this row.
    pub source_digest: Digest32,
    pub key: LegKey,
    /// Exact sum of contributing `amount_minor` values (`> 0`).
    pub amount_minor: i128,
    /// Complete RFC 6962 inclusion proofs for every contributing ledger slice line.
    pub leaf_proofs: Vec<LeafInclusionProof>,
}

/// One summary posting leg obtained by folding [`DetailRow`]s by `(account, unit, dimensions, side)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryLeg {
    pub key: LegKey,
    pub amount_minor: i128,
}

/// One bounded, balanced, Merkle-folded posting batch (`FMT-POST-1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldedBatch {
    /// Canonical idempotency key: `fmine1:<book>:<slot_kind>:<site>:<family>[.p<i>]:<period>:g<gen>`.
    pub idempotency_key: String,
    pub feed: String,
    pub batch_key: String,
    pub effective_date: String,
    /// Deterministic split label (`"all"`, `"cc:<cc>"`, `"cc:<cc>/prod:<prod>"`, or chunk suffix).
    pub split_label: String,
    /// Declared decimal scale for every unit appearing in `rows` / `summary_legs`.
    pub unit_decimals: BTreeMap<String, u8>,
    /// Detail rows sorted strictly ascending by `source_digest` (`1..=128`).
    pub rows: Vec<DetailRow>,
    /// Folded summary legs sorted canonically (`1..=32`).
    pub summary_legs: Vec<SummaryLeg>,
    /// Exact FA canonical binary byte size of `fa:external-subledger-detail:v1` (`<= 8,192`).
    pub fa_wire_bytes: usize,
    /// BLAKE3 digest of this batch's canonical `FMT-POST-1` payload.
    pub batch_digest: Digest32,
}

/// Complete folding result for one posting slot (1 batch when within limits, or deterministic
/// multi-batch overflow split preserving exact global conservation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldSlotResult {
    pub batches: Vec<FoldedBatch>,
    /// Exact total folded minor units across all split batches keyed by [`LegKey`].
    pub total_folded_by_leg: BTreeMap<LegKey, i128>,
    /// True if overflow splitting occurred.
    pub was_split: bool,
}

/// Builds and validates a §21.3.4 canonical idempotency key (`<= 64` bytes).
///
/// Format: `fmine1:<book>:<slot_kind>:<site>:<family_or_step>:<period>:g<gen>`.
/// The separator `:` is excluded from components and `.p<digits>` is reserved for split parts.
pub fn build_idempotency_key(
    book_id: &str,
    slot_kind: &str,
    site_id: &str,
    family_or_step: &str,
    period: &str,
    generation: u32,
) -> Result<String, Refusal> {
    if let Some((_, part)) = family_or_step.rsplit_once(".p")
        && !part.is_empty()
        && part.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "family_or_step cannot end in .p followed by digits, which denotes a split part",
        ));
    }
    format_idempotency_key(
        book_id,
        slot_kind,
        site_id,
        family_or_step,
        period,
        generation,
    )
}

fn format_idempotency_key(
    book_id: &str,
    slot_kind: &str,
    site_id: &str,
    family_or_step: &str,
    period: &str,
    generation: u32,
) -> Result<String, Refusal> {
    for (value, limit, field) in [
        (book_id, 32, "book_id"),
        (slot_kind, 16, "slot_kind"),
        (site_id, 24, "site_id"),
        (family_or_step, 32, "family_or_step"),
        (period, 16, "period"),
    ] {
        validate_fa_ident(value, limit, field)?;
        if value.contains(':') {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("{field} cannot contain the idempotency key separator ':'"),
            ));
        }
    }
    if !matches!(slot_kind, "extsub" | "close" | "sale" | "mirror") {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("unsupported slot_kind '{slot_kind}' (expected extsub|close|sale|mirror)"),
        ));
    }
    let key =
        format!("fmine1:{book_id}:{slot_kind}:{site_id}:{family_or_step}:{period}:g{generation}");
    if key.len() > FA_MAX_IDEMPOTENCY_KEY_BYTES {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "idempotency key '{key}' is {} bytes, exceeding FA max {FA_MAX_IDEMPOTENCY_KEY_BYTES}",
                key.len()
            ),
        ));
    }
    Ok(key)
}

/// Computes the **exact** canonical FA `fa:external-subledger-detail:v1` encoded byte length
/// matching `franken_accounting/crates/fa-journal/src/external_subledger.rs:134-158`.
///
/// Header = `31 (format) + 16 (book_id) + 4 + feed.len() + 4 + batch_key.len() + 4 (date) + 4 (row_count)`
///        = `63 + feed.len() + batch_key.len()`.
/// Per row = `32 (source_digest) + 16 (account VId) + 1 (side) + 4 (unit) + 16 (mantissa) + 4 (dim_count) + 20 * dims`
///         = `73 + 20 * dims`.
#[must_use]
pub fn fa_external_detail_wire_bytes(
    feed: &str,
    batch_key: &str,
    row_dim_counts: impl IntoIterator<Item = usize>,
) -> usize {
    let mut total = 63usize
        .saturating_add(feed.len())
        .saturating_add(batch_key.len());
    for dims in row_dim_counts {
        total = total.saturating_add(fa_detail_row_wire_bytes(dims));
    }
    total
}

fn fa_detail_row_wire_bytes(dimensions: usize) -> usize {
    73usize.saturating_add(dimensions.saturating_mul(20))
}

/// Folds balanced FrankenMining operational movements into one or more verified `FMT-POST-1`
/// batches strictly obeying `<= 128` rows, `<= 32` summary legs, and `<= 8,192` FA wire bytes.
pub fn fold_slot(
    req: &FoldSlotRequest,
    movements: &[SourceMovement],
) -> Result<FoldSlotResult, Refusal> {
    validate_request(req)?;
    validate_movements(req, movements)?;

    // Compute exact expected global totals across all input movements before any split.
    let expected_totals = sum_movements_by_leg(movements)?;

    // Sort movements canonically for order-independent deterministic folding.
    let mut sorted: Vec<&SourceMovement> = movements.iter().collect();
    sorted.sort_by(|a, b| {
        a.cost_center
            .cmp(&b.cost_center)
            .then_with(|| a.product.cmp(&b.product))
            .then_with(|| a.movement_id.cmp(&b.movement_id))
    });

    // Fast path: try folding the entire slot as a single batch.
    let base_key = build_idempotency_key(
        &req.book_id,
        &req.slot_kind,
        &req.site_id,
        &req.family_or_step,
        &req.period,
        req.generation,
    )?;
    if let Some(batch) = try_build_bounded_batch(req, &base_key, &base_key, "all", &sorted)? {
        verify_folded_batch(&batch)?;
        return Ok(FoldSlotResult {
            batches: vec![batch],
            total_folded_by_leg: expected_totals,
            was_split: false,
        });
    }

    // Overflow split step 1: partition deterministically by `cost_center` (§21.3.4).
    let mut by_cc: BTreeMap<&str, Vec<&SourceMovement>> = BTreeMap::new();
    for m in &sorted {
        by_cc.entry(m.cost_center.as_str()).or_default().push(*m);
    }

    let mut groups: Vec<(String, Vec<&SourceMovement>)> = Vec::new();
    for (cc, cc_moves) in by_cc {
        if fitting_split_prefix(req, groups.len(), &cc_moves)? == cc_moves.len() {
            groups.push((format!("cc:{cc}"), cc_moves));
            continue;
        }
        // Overflow split step 2: partition deterministically by `product` (§21.3.4).
        let mut by_prod: BTreeMap<&str, Vec<&SourceMovement>> = BTreeMap::new();
        for m in cc_moves {
            by_prod.entry(m.product.as_str()).or_default().push(m);
        }
        for (prod, prod_moves) in by_prod {
            if fitting_split_prefix(req, groups.len(), &prod_moves)? == prod_moves.len() {
                groups.push((format!("cc:{cc}/prod:{prod}"), prod_moves));
                continue;
            }
            // Overflow split step 3: pack whole balanced movements greedily (never splitting a
            // single movement or inserting a plug).
            let mut remaining = prod_moves.as_slice();
            let mut chunk_idx = 0;
            while let Some(first) = remaining.first() {
                let fit = fitting_split_prefix(req, groups.len(), remaining)?;
                if fit == 0 {
                    return Err(Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        format!(
                            "atomic movement '{}' alone exceeds workpaper limits (<= {MAX_DETAIL_ROWS} rows, <= {MAX_SUMMARY_LEGS} legs, <= {MAX_DETAIL_BYTES} FA wire bytes, <= {MAX_PROOFS_PER_ROW} proofs per row)",
                            first.movement_id
                        ),
                    ));
                }
                let (chunk, rest) = remaining.split_at(fit);
                groups.push((
                    format!("cc:{cc}/prod:{prod}/part:{chunk_idx}"),
                    chunk.to_vec(),
                ));
                remaining = rest;
                chunk_idx += 1;
            }
        }
    }

    let mut batches = Vec::with_capacity(groups.len());
    for (idx, (label, grp)) in groups.into_iter().enumerate() {
        let idempotency_key = split_idempotency_key(req, idx)?;
        let Some(batch) =
            try_build_bounded_batch(req, &idempotency_key, &idempotency_key, &label, &grp)?
        else {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                format!(
                    "split batch {idx} ('{label}') still exceeds FA detail limits with final key '{idempotency_key}'"
                ),
            ));
        };
        verify_folded_batch(&batch)?;
        batches.push(batch);
    }

    // Verify exact global conservation across all split batches (`PO-BULL-3`).
    let mut actual_totals: BTreeMap<LegKey, i128> = BTreeMap::new();
    for b in &batches {
        for leg in &b.summary_legs {
            let entry = actual_totals.entry(leg.key.clone()).or_insert(0);
            *entry = entry.checked_add(leg.amount_minor).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "i128 overflow summing folded summary legs",
                )
            })?;
        }
    }
    if actual_totals != expected_totals {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            "split Merkle-folded summary legs failed global conservation check against input movements",
        ));
    }

    Ok(FoldSlotResult {
        batches,
        total_folded_by_leg: actual_totals,
        was_split: true,
    })
}

/// Independently verifies EVERY `FMT-POST-1`, `FA-ACC-04`, `INV-005`, and `PO-BULL-3` invariant
/// of a [`FoldedBatch`]:
/// 1. Bounds: `1 <= rows.len() <= 128`, `1 <= summary_legs.len() <= 32`, `fa_wire_bytes <= 8,192`.
/// 2. Detail row integrity: non-zero, unique, strictly increasing `source_digest`s; positive
///    `amount_minor`; strictly ordered `<= 8` dimensions; declared `unit_decimals`.
/// 3. Exact MMR descent (`PO-BULL-3`): every embedded [`LeafInclusionProof`] hashes cleanly and
///    passes `fmine_ledger::mmr::verify_inclusion` against `row.source_digest`, and the proof
///    amounts sum exactly to `row.amount_minor`. A source line occurs once across all rows.
/// 4. Exact folding (`FA-ACC-04`): folding `rows` by `LegKey` equals `summary_legs` identically
///    (any tampering or non-folding summary refuses with `FMINE-REF-101`).
/// 5. Exact balance (`INV-005`): debits equal credits per currency unit (zero plugs).
/// 6. Exact `fa_wire_bytes` and `batch_digest` integrity.
pub fn verify_folded_batch(batch: &FoldedBatch) -> Result<Digest32, Refusal> {
    validate_fa_ident(&batch.feed, FA_MAX_FEED_BYTES, "feed")?;
    validate_fa_ident(&batch.batch_key, FA_MAX_BATCH_KEY_BYTES, "batch_key")?;
    validate_fa_ident(
        &batch.idempotency_key,
        FA_MAX_IDEMPOTENCY_KEY_BYTES,
        "idempotency_key",
    )?;
    validate_iso_date(&batch.effective_date)?;
    if batch.split_label.len() > MAX_SPLIT_LABEL_BYTES
        || batch.unit_decimals.is_empty()
        || batch.unit_decimals.len() > MAX_UNIT_DECLARATIONS
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "FMT-POST-1 split label or unit declaration count exceeds its encoding bounds",
        ));
    }
    for (unit, &scale) in &batch.unit_decimals {
        validate_unit_scale(unit, scale)?;
    }

    if batch.rows.is_empty() || batch.rows.len() > MAX_DETAIL_ROWS {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "detail row count {} outside 1..={MAX_DETAIL_ROWS}",
                batch.rows.len()
            ),
        ));
    }
    if batch.summary_legs.is_empty() || batch.summary_legs.len() > MAX_SUMMARY_LEGS {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "summary leg count {} outside 1..={MAX_SUMMARY_LEGS}",
                batch.summary_legs.len()
            ),
        ));
    }

    let computed_wire = fa_external_detail_wire_bytes(
        &batch.feed,
        &batch.batch_key,
        batch.rows.iter().map(|r| r.key.dimensions.len()),
    );
    if computed_wire != batch.fa_wire_bytes {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            format!(
                "recorded fa_wire_bytes {} != computed {computed_wire}",
                batch.fa_wire_bytes
            ),
        ));
    }
    if computed_wire > MAX_DETAIL_BYTES {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "FA external detail wire size {computed_wire} exceeds {MAX_DETAIL_BYTES} byte bound"
            ),
        ));
    }

    // Verify strictly increasing non-zero source digests, positive amounts, MMR inclusion proofs,
    // and recompute expected summary legs from detail rows.
    let mut prev_digest: Option<Digest32> = None;
    let mut seen_leaf_keys = BTreeSet::new();
    let mut folded_map: BTreeMap<LegKey, i128> = BTreeMap::new();
    for row in &batch.rows {
        if row.source_digest == Digest32([0; 32]) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "detail row carries all-zero source_digest",
            ));
        }
        if let Some(prev) = prev_digest
            && prev >= row.source_digest
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "detail row source_digests must be unique and strictly increasing",
            ));
        }
        prev_digest = Some(row.source_digest);

        validate_leg_key(&row.key, &batch.unit_decimals)?;
        if row.amount_minor <= 0 {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "detail row amount_minor must be strictly positive",
            ));
        }
        if row.leaf_proofs.is_empty() || row.leaf_proofs.len() > MAX_PROOFS_PER_ROW {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "detail row must carry 1..=65536 RFC 6962 leaf inclusion proofs",
            ));
        }
        let tree_size = row.leaf_proofs.len() as u64;
        let mut proof_sum: i128 = 0;
        let mut prev_leaf_key: Option<(Digest32, &str, u32)> = None;
        for (expected_idx, lp) in row.leaf_proofs.iter().enumerate() {
            if lp.leaf_index != expected_idx as u64 || lp.tree_size != tree_size {
                return Err(Refusal::new(
                    RefusalCode::DigestMismatch505,
                    format!(
                        "leaf proof index/size mismatch: got ({}, {}), expected ({expected_idx}, {tree_size})",
                        lp.leaf_index, lp.tree_size
                    ),
                ));
            }
            let cur_leaf_key = (lp.ledger_batch_digest, lp.movement_id.as_str(), lp.line_seq);
            if let Some(prev) = prev_leaf_key
                && prev >= cur_leaf_key
            {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "detail row leaf_proofs must have unique, strictly ascending (ledger_batch_digest, movement_id, line_seq)",
                ));
            }
            prev_leaf_key = Some(cur_leaf_key);
            validate_fa_ident(&lp.movement_id, MAX_MOVEMENT_ID_BYTES, "movement_id")?;
            if !seen_leaf_keys.insert(cur_leaf_key) {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "proof source (ledger_batch_digest, movement_id, line_seq) already occurs in another detail row",
                ));
            }
            if lp.ledger_batch_digest == Digest32([0; 32]) || lp.amount_minor <= 0 {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "leaf proof requires non-zero ledger_batch_digest and positive amount_minor",
                ));
            }
            if lp.proof_path.len() > MAX_PROOF_DEPTH {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "leaf proof path exceeds depth limit",
                ));
            }
            let payload = encode_leaf_payload(
                &row.key,
                &lp.ledger_batch_digest,
                &lp.movement_id,
                lp.line_seq,
                lp.amount_minor,
            );
            let lh = leaf_hash(&payload);
            verify_inclusion(
                lp.leaf_index,
                lp.tree_size,
                &lh,
                &row.source_digest,
                &lp.proof_path,
            )
            .map_err(|e| {
                Refusal::new(
                    RefusalCode::DigestMismatch505,
                    format!(
                        "RFC 6962 inclusion proof failed for leaf {}: {e}",
                        lp.leaf_index
                    ),
                )
            })?;
            proof_sum = proof_sum.checked_add(lp.amount_minor).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "i128 overflow summing leaf proof amounts",
                )
            })?;
        }
        if proof_sum != row.amount_minor {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "detail row amount {} does not equal sum of its MMR leaf proofs {}",
                    row.amount_minor, proof_sum
                ),
            ));
        }

        let entry = folded_map.entry(row.key.clone()).or_insert(0);
        *entry = entry.checked_add(row.amount_minor).ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "i128 overflow folding detail rows into summary legs",
            )
        })?;
    }

    // Exact folding check (`FA-ACC-04` non-folding summary refusal).
    let expected_legs: Vec<SummaryLeg> = folded_map
        .into_iter()
        .map(|(key, amount_minor)| SummaryLeg { key, amount_minor })
        .collect();
    if expected_legs != batch.summary_legs {
        return Err(Refusal::new(
            RefusalCode::Conservation101,
            "summary legs do not fold exactly from detail rows (FA-ACC-04 / PO-BULL-3)",
        ));
    }

    // Balance check per currency unit (`INV-005`, zero plugs).
    let mut net_by_unit: BTreeMap<&str, i128> = BTreeMap::new();
    for leg in &batch.summary_legs {
        let signed = match leg.key.side {
            PostingSide::Debit => leg.amount_minor,
            PostingSide::Credit => leg.amount_minor.checked_neg().ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "i128 overflow negating credit amount",
                )
            })?,
        };
        let entry = net_by_unit.entry(leg.key.unit.as_str()).or_insert(0);
        *entry = entry.checked_add(signed).ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "i128 overflow checking currency balance",
            )
        })?;
    }
    for (unit, net) in net_by_unit {
        if net != 0 {
            return Err(Refusal::new(
                RefusalCode::Conservation101,
                format!(
                    "folded batch is unbalanced in unit '{unit}': debit - credit = {net} minor units"
                ),
            ));
        }
    }

    let computed_digest = compute_batch_digest(batch);
    if computed_digest != batch.batch_digest {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "folded batch digest does not match canonical contents",
        ));
    }
    Ok(computed_digest)
}

/// Encodes a verified [`FoldedBatch`] into a canonical `FMT-POST-1` (`FMNE` / `POST` v1) binary frame.
pub fn encode_fmt_post_1(batch: &FoldedBatch) -> Result<Vec<u8>, Refusal> {
    verify_folded_batch(batch)?;
    let mut enc = Encoder::new_frame(FMT_POST_1_TAG, FMT_POST_1_VERSION);
    encode_batch_body(&mut enc, batch);
    enc.put_fixed(batch.batch_digest.as_bytes());
    Ok(enc.finish())
}

/// Decodes and verifies a canonical `FMT-POST-1` binary frame, refusing corrupted CRC, magic,
/// version, non-folding summary, or invalid MMR proofs.
pub fn decode_fmt_post_1(bytes: &[u8]) -> Result<FoldedBatch, Refusal> {
    let mut dec = Decoder::open_frame(
        bytes,
        FMT_POST_1_TAG,
        FMT_POST_1_VERSION,
        FMT_POST_1_VERSION,
    )
    .map_err(|e| {
        Refusal::new(
            RefusalCode::DigestMismatch505,
            format!("FMT-POST-1 frame error: {e}"),
        )
    })?;

    let idempotency_key = dec
        .get_str(FA_MAX_IDEMPOTENCY_KEY_BYTES)
        .map_err(codec_err)?
        .to_string();
    let feed = dec
        .get_str(FA_MAX_FEED_BYTES)
        .map_err(codec_err)?
        .to_string();
    let batch_key = dec
        .get_str(FA_MAX_BATCH_KEY_BYTES)
        .map_err(codec_err)?
        .to_string();
    let effective_date = dec.get_str(16).map_err(codec_err)?.to_string();
    let split_label = dec
        .get_str(MAX_SPLIT_LABEL_BYTES)
        .map_err(codec_err)?
        .to_string();

    let unit_count = dec.get_u32().map_err(codec_err)? as usize;
    if unit_count == 0 || unit_count > MAX_UNIT_DECLARATIONS {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "FMT-POST-1 unit_decimals count outside 1..=64",
        ));
    }
    let mut unit_decimals = BTreeMap::new();
    let mut prev_unit: Option<String> = None;
    for _ in 0..unit_count {
        let u = dec.get_str(16).map_err(codec_err)?.to_string();
        let scale = dec.get_u8().map_err(codec_err)?;
        if let Some(prev) = &prev_unit
            && prev.as_str() >= u.as_str()
        {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "FMT-POST-1 duplicate or non-canonical currency order in unit_decimals",
            ));
        }
        prev_unit = Some(u.clone());
        unit_decimals.insert(u, scale);
    }

    let row_count = dec.get_u32().map_err(codec_err)? as usize;
    if row_count == 0 || row_count > MAX_DETAIL_ROWS {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("FMT-POST-1 row count {row_count} outside 1..={MAX_DETAIL_ROWS}"),
        ));
    }
    if row_count.saturating_mul(52) > dec.remaining() {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "FMT-POST-1 row count exceeds remaining frame bytes",
        ));
    }
    let mut rows = Vec::with_capacity(row_count);
    for _ in 0..row_count {
        let source_digest = Digest32(dec.get_fixed::<32>().map_err(codec_err)?);
        let key = decode_leg_key(&mut dec)?;
        let amount_minor = dec.get_i128().map_err(codec_err)?;
        let proof_count = dec.get_u32().map_err(codec_err)? as usize;
        if proof_count == 0 || proof_count > MAX_PROOFS_PER_ROW {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                "FMT-POST-1 leaf proof count outside bounds",
            ));
        }
        if proof_count.saturating_mul(72) > dec.remaining() {
            return Err(Refusal::new(
                RefusalCode::DigestMismatch505,
                "FMT-POST-1 leaf proof count exceeds remaining frame bytes",
            ));
        }
        let mut leaf_proofs = Vec::with_capacity(proof_count);
        for _ in 0..proof_count {
            let leaf_index = dec.get_u64().map_err(codec_err)?;
            let tree_size = dec.get_u64().map_err(codec_err)?;
            let ledger_batch_digest = Digest32(dec.get_fixed::<32>().map_err(codec_err)?);
            let movement_id = dec
                .get_str(MAX_MOVEMENT_ID_BYTES)
                .map_err(codec_err)?
                .to_string();
            let line_seq = dec.get_u32().map_err(codec_err)?;
            let lp_amount = dec.get_i128().map_err(codec_err)?;
            let path_len = dec.get_u32().map_err(codec_err)? as usize;
            if path_len > MAX_PROOF_DEPTH {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    "FMT-POST-1 proof path depth exceeded",
                ));
            }
            if path_len.saturating_mul(32) > dec.remaining() {
                return Err(Refusal::new(
                    RefusalCode::DigestMismatch505,
                    "FMT-POST-1 proof path exceeds remaining frame bytes",
                ));
            }
            let mut proof_path = Vec::with_capacity(path_len);
            for _ in 0..path_len {
                proof_path.push(Digest32(dec.get_fixed::<32>().map_err(codec_err)?));
            }
            leaf_proofs.push(LeafInclusionProof {
                leaf_index,
                tree_size,
                ledger_batch_digest,
                movement_id,
                line_seq,
                amount_minor: lp_amount,
                proof_path,
            });
        }
        rows.push(DetailRow {
            source_digest,
            key,
            amount_minor,
            leaf_proofs,
        });
    }

    let leg_count = dec.get_u32().map_err(codec_err)? as usize;
    if leg_count == 0 || leg_count > MAX_SUMMARY_LEGS {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("FMT-POST-1 summary leg count {leg_count} outside 1..={MAX_SUMMARY_LEGS}"),
        ));
    }
    if leg_count.saturating_mul(20) > dec.remaining() {
        return Err(Refusal::new(
            RefusalCode::DigestMismatch505,
            "FMT-POST-1 summary leg count exceeds remaining frame bytes",
        ));
    }
    let mut summary_legs = Vec::with_capacity(leg_count);
    for _ in 0..leg_count {
        let key = decode_leg_key(&mut dec)?;
        let amount_minor = dec.get_i128().map_err(codec_err)?;
        summary_legs.push(SummaryLeg { key, amount_minor });
    }

    let fa_wire_bytes = usize::try_from(dec.get_u64().map_err(codec_err)?).map_err(|_| {
        Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "FMT-POST-1 fa_wire_bytes exceeds host usize",
        )
    })?;
    let batch_digest = Digest32(dec.get_fixed::<32>().map_err(codec_err)?);
    dec.finish().map_err(codec_err)?;

    let batch = FoldedBatch {
        idempotency_key,
        feed,
        batch_key,
        effective_date,
        split_label,
        unit_decimals,
        rows,
        summary_legs,
        fa_wire_bytes,
        batch_digest,
    };
    verify_folded_batch(&batch)?;
    Ok(batch)
}

impl FoldedBatch {
    /// Renders the exact canonical JSON input consumed by `fa subledger detail --input <file>`
    /// (`FACT`, verified against `franken_accounting/crates/fa-cli/src/external_subledger.rs:81-143`).
    ///
    /// Current FA `subledger detail` JSON accepts only `entity` and `party` dimension fields on a
    /// row, and resolves those fields to fixed dimension IDs. Custom kinds require chart-leaf
    /// encoding per §21.3.6 and remain intact in `FMT-POST-1` binary frames.
    pub fn to_fa_subledger_json(&self) -> Result<String, Refusal> {
        verify_folded_batch(self)?;
        let mut row_strs = Vec::with_capacity(self.rows.len());
        for row in &self.rows {
            let scale = *self.unit_decimals.get(&row.key.unit).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::UndeclaredUnitBasisOrTz107,
                    format!("unit '{}' lacks declared decimal scale", row.key.unit),
                )
            })?;
            let formatted_amt = format_minor_amount(row.amount_minor, scale, &row.key.unit)?;
            let mut entity: Option<&str> = None;
            let mut party: Option<&str> = None;
            for dim in &row.key.dimensions {
                match (dim.key.as_str(), dim.kind_id) {
                    ("entity", FA_ENTITY_DIMENSION) => entity = Some(dim.value.as_str()),
                    ("party", FA_PARTY_DIMENSION) => party = Some(dim.value.as_str()),
                    _ => {
                        return Err(Refusal::new(
                            RefusalCode::UndeclaredUnitBasisOrTz107,
                            format!(
                                "dimension '{}' with ID {} cannot be serialized into FA detail JSON (declare 'entity' with ID {FA_ENTITY_DIMENSION} or 'party' with ID {FA_PARTY_DIMENSION}, or use chart leaves)",
                                dim.key, dim.kind_id
                            ),
                        ));
                    }
                }
            }
            let mut extra = String::new();
            if let Some(e) = entity {
                extra.push_str(&format!(",\"entity\":\"{}\"", escape_json(e)));
            }
            if let Some(p) = party {
                extra.push_str(&format!(",\"party\":\"{}\"", escape_json(p)));
            }
            row_strs.push(format!(
                "{{\"source_digest\":\"{}\",\"account\":\"{}\",\"side\":\"{}\",\"amount\":\"{}\"{extra}}}",
                row.source_digest.to_hex(),
                escape_json(&row.key.account),
                row.key.side.as_fa_str(),
                escape_json(&formatted_amt),
            ));
        }
        Ok(format!(
            "{{\"feed\":\"{}\",\"batch_key\":\"{}\",\"effective_date\":\"{}\",\"rows\":[{}]}}",
            escape_json(&self.feed),
            escape_json(&self.batch_key),
            escape_json(&self.effective_date),
            row_strs.join(","),
        ))
    }
}

/// Formats a strictly positive integer minor-unit amount using exact integer arithmetic (zero floats).
pub fn format_minor_amount(
    amount_minor: i128,
    decimals: u8,
    unit: &str,
) -> Result<String, Refusal> {
    if amount_minor <= 0 {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "FA subledger amount must be strictly positive",
        ));
    }
    if decimals > 12 {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!("unit '{unit}' decimal scale {decimals} exceeds max 12"),
        ));
    }
    if decimals == 0 {
        return Ok(format!("{amount_minor} {unit}"));
    }
    let factor = 10i128.pow(u32::from(decimals));
    let whole = amount_minor / factor;
    let frac = amount_minor % factor;
    let width = usize::from(decimals);
    Ok(format!("{whole}.{frac:0width$} {unit}"))
}

// ---------------------------------------------------------------------------
// Internal helpers
// ---------------------------------------------------------------------------

fn validate_request(req: &FoldSlotRequest) -> Result<(), Refusal> {
    let _ = build_idempotency_key(
        &req.book_id,
        &req.slot_kind,
        &req.site_id,
        &req.family_or_step,
        &req.period,
        req.generation,
    )?;
    validate_fa_ident(&req.feed, FA_MAX_FEED_BYTES, "feed")?;
    validate_iso_date(&req.effective_date)?;
    if req.unit_decimals.is_empty() {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            "unit_decimals must declare at least one unit scale",
        ));
    }
    for (unit, &scale) in &req.unit_decimals {
        validate_unit_scale(unit, scale)?;
    }
    Ok(())
}

fn validate_unit_scale(unit: &str, scale: u8) -> Result<(), Refusal> {
    validate_fa_ident(unit, 16, "unit")?;
    if scale > 12 {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!("unit '{unit}' decimal scale {scale} exceeds max 12"),
        ));
    }
    Ok(())
}

fn validate_movements(req: &FoldSlotRequest, movements: &[SourceMovement]) -> Result<(), Refusal> {
    if movements.is_empty() {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "cannot Merkle-fold an empty movement slice",
        ));
    }
    let mut seen_ids = BTreeSet::new();
    for m in movements {
        validate_fa_ident(&m.movement_id, MAX_MOVEMENT_ID_BYTES, "movement_id")?;
        validate_fa_ident(&m.cost_center, 64, "cost_center")?;
        validate_fa_ident(&m.product, 64, "product")?;
        if !seen_ids.insert(m.movement_id.as_str()) {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("duplicate movement_id '{}'", m.movement_id),
            ));
        }
        if m.lines.is_empty() {
            return Err(Refusal::new(
                RefusalCode::OutsidePhysicalDomain109,
                format!("movement '{}' has zero lines", m.movement_id),
            ));
        }
        let mut net_by_unit: BTreeMap<&str, i128> = BTreeMap::new();
        let mut seen_seq = BTreeSet::new();
        for line in &m.lines {
            if !seen_seq.insert((line.ledger_batch_digest, line.line_seq)) {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "movement '{}' has duplicate (ledger_batch_digest, line_seq={})",
                        m.movement_id, line.line_seq
                    ),
                ));
            }
            if line.ledger_batch_digest == Digest32([0; 32]) {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "movement '{}' line {} has zero ledger_batch_digest",
                        m.movement_id, line.line_seq
                    ),
                ));
            }
            if line.amount_minor <= 0 {
                return Err(Refusal::new(
                    RefusalCode::OutsidePhysicalDomain109,
                    format!(
                        "movement '{}' line {} amount_minor {} must be > 0",
                        m.movement_id, line.line_seq, line.amount_minor
                    ),
                ));
            }
            let key = LegKey {
                account: line.account.clone(),
                side: line.side,
                unit: line.unit.clone(),
                dimensions: line.dimensions.clone(),
            };
            validate_leg_key(&key, &req.unit_decimals)?;
            let signed = match line.side {
                PostingSide::Debit => line.amount_minor,
                PostingSide::Credit => line.amount_minor.checked_neg().ok_or_else(|| {
                    Refusal::new(
                        RefusalCode::NumericalCertificateFailed207,
                        "i128 overflow negating credit line",
                    )
                })?,
            };
            let entry = net_by_unit.entry(line.unit.as_str()).or_insert(0);
            *entry = entry.checked_add(signed).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "i128 overflow checking movement balance",
                )
            })?;
        }
        for (unit, net) in net_by_unit {
            if net != 0 {
                return Err(Refusal::new(
                    RefusalCode::Conservation101,
                    format!(
                        "movement '{}' is unbalanced in unit '{unit}': debit - credit = {net} minor units (INV-005; never plugged)",
                        m.movement_id
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn sum_movements_by_leg(movements: &[SourceMovement]) -> Result<BTreeMap<LegKey, i128>, Refusal> {
    let mut totals = BTreeMap::new();
    for m in movements {
        for line in &m.lines {
            let key = LegKey {
                account: line.account.clone(),
                side: line.side,
                unit: line.unit.clone(),
                dimensions: line.dimensions.clone(),
            };
            let entry = totals.entry(key).or_insert(0i128);
            *entry = entry.checked_add(line.amount_minor).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "i128 overflow summing input movements",
                )
            })?;
        }
    }
    Ok(totals)
}

fn split_idempotency_key(req: &FoldSlotRequest, index: usize) -> Result<String, Refusal> {
    format_idempotency_key(
        &req.book_id,
        &req.slot_kind,
        &req.site_id,
        &format!("{}.p{index}", req.family_or_step),
        &req.period,
        req.generation,
    )
}

fn fitting_split_prefix(
    req: &FoldSlotRequest,
    index: usize,
    movements: &[&SourceMovement],
) -> Result<usize, Refusal> {
    let key = split_idempotency_key(req, index)?;
    Ok(match group_bounded_rows(req, &key, movements) {
        BatchRows::Fits { .. } => movements.len(),
        BatchRows::Overflow { fit } => fit,
    })
}

struct Contrib<'a> {
    ledger_batch_digest: Digest32,
    movement_id: &'a str,
    line_seq: u32,
    amount_minor: i128,
}

type RowGroupKey<'a> = (LegKey, Option<(Digest32, &'a str, u32)>);

enum BatchRows<'a> {
    Fits {
        groups: BTreeMap<RowGroupKey<'a>, Vec<Contrib<'a>>>,
        wire_bytes: usize,
    },
    Overflow {
        // Exclude the entire movement whose first non-fitting line was reached.
        fit: usize,
    },
}

fn group_bounded_rows<'a>(
    req: &FoldSlotRequest,
    batch_key: &str,
    movements: &[&'a SourceMovement],
) -> BatchRows<'a> {
    let mut groups: BTreeMap<RowGroupKey<'_>, Vec<Contrib<'_>>> = BTreeMap::new();
    let mut summary_keys = BTreeSet::new();
    let mut wire_bytes = fa_external_detail_wire_bytes(&req.feed, batch_key, []);
    for (index, movement) in movements.iter().enumerate() {
        for line in &movement.lines {
            let key = LegKey {
                account: line.account.clone(),
                side: line.side,
                unit: line.unit.clone(),
                dimensions: line.dimensions.clone(),
            };
            let slice_tag = match req.granularity {
                FoldGranularity::AggregateByBucket => None,
                FoldGranularity::PerMovementSlice => Some((
                    line.ledger_batch_digest,
                    movement.movement_id.as_str(),
                    line.line_seq,
                )),
            };
            let row_count = groups.len();
            let contributions = match groups.entry((key, slice_tag)) {
                Entry::Occupied(row) => row.into_mut(),
                Entry::Vacant(row) => {
                    let leg = &row.key().0;
                    wire_bytes =
                        wire_bytes.saturating_add(fa_detail_row_wire_bytes(leg.dimensions.len()));
                    summary_keys.insert(leg.clone());
                    if row_count == MAX_DETAIL_ROWS
                        || wire_bytes > MAX_DETAIL_BYTES
                        || summary_keys.len() > MAX_SUMMARY_LEGS
                    {
                        return BatchRows::Overflow { fit: index };
                    }
                    row.insert(Vec::new())
                }
            };
            if contributions.len() == MAX_PROOFS_PER_ROW {
                return BatchRows::Overflow { fit: index };
            }
            contributions.push(Contrib {
                ledger_batch_digest: line.ledger_batch_digest,
                movement_id: movement.movement_id.as_str(),
                line_seq: line.line_seq,
                amount_minor: line.amount_minor,
            });
        }
    }
    BatchRows::Fits { groups, wire_bytes }
}

fn try_build_bounded_batch(
    req: &FoldSlotRequest,
    idempotency_key: &str,
    batch_key: &str,
    split_label: &str,
    movements: &[&SourceMovement],
) -> Result<Option<FoldedBatch>, Refusal> {
    let BatchRows::Fits { groups, wire_bytes } = group_bounded_rows(req, batch_key, movements)
    else {
        return Ok(None);
    };

    let mut summary_map: BTreeMap<LegKey, i128> = BTreeMap::new();
    let mut rows = Vec::with_capacity(groups.len());
    let mut used_units = BTreeMap::new();

    for ((key, _slice_tag), mut contribs) in groups {
        contribs.sort_by(|a, b| {
            a.ledger_batch_digest
                .cmp(&b.ledger_batch_digest)
                .then_with(|| a.movement_id.cmp(b.movement_id))
                .then_with(|| a.line_seq.cmp(&b.line_seq))
        });

        let mut mmr = Mmr::new();
        let mut row_total: i128 = 0;
        for c in &contribs {
            let payload = encode_leaf_payload(
                &key,
                &c.ledger_batch_digest,
                c.movement_id,
                c.line_seq,
                c.amount_minor,
            );
            mmr.push(&payload).map_err(|e| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("MMR push failed: {e}"),
                )
            })?;
            row_total = row_total.checked_add(c.amount_minor).ok_or_else(|| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    "i128 overflow summing detail row",
                )
            })?;
        }
        let tree_size = mmr.len();
        let source_digest = mmr.root();
        if source_digest == Digest32([0; 32]) {
            return Err(Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "MMR produced all-zero root",
            ));
        }

        let mut leaf_proofs = Vec::with_capacity(contribs.len());
        for (idx, c) in contribs.iter().enumerate() {
            let proof_path = mmr.inclusion_proof(idx as u64, tree_size).map_err(|e| {
                Refusal::new(
                    RefusalCode::NumericalCertificateFailed207,
                    format!("MMR inclusion proof generation failed: {e}"),
                )
            })?;
            leaf_proofs.push(LeafInclusionProof {
                leaf_index: idx as u64,
                tree_size,
                ledger_batch_digest: c.ledger_batch_digest,
                movement_id: c.movement_id.to_string(),
                line_seq: c.line_seq,
                amount_minor: c.amount_minor,
                proof_path,
            });
        }

        if let Some(&scale) = req.unit_decimals.get(&key.unit) {
            used_units.insert(key.unit.clone(), scale);
        }
        let s_entry = summary_map.entry(key.clone()).or_insert(0);
        *s_entry = s_entry.checked_add(row_total).ok_or_else(|| {
            Refusal::new(
                RefusalCode::NumericalCertificateFailed207,
                "i128 overflow summing summary leg",
            )
        })?;

        rows.push(DetailRow {
            source_digest,
            key,
            amount_minor: row_total,
            leaf_proofs,
        });
    }

    // Sort detail rows strictly ascending by `source_digest` per FA `external_subledger.rs:109`.
    rows.sort_by_key(|a| a.source_digest);
    if rows
        .windows(2)
        .any(|pair| pair[0].source_digest == pair[1].source_digest)
    {
        return Err(Refusal::new(
            RefusalCode::NonIdentifiableAttribution104,
            "distinct detail rows collided on source_digest MMR root",
        ));
    }

    let summary_legs: Vec<SummaryLeg> = summary_map
        .into_iter()
        .map(|(key, amount_minor)| SummaryLeg { key, amount_minor })
        .collect();

    let mut batch = FoldedBatch {
        idempotency_key: idempotency_key.to_string(),
        feed: req.feed.clone(),
        batch_key: batch_key.to_string(),
        effective_date: req.effective_date.clone(),
        split_label: split_label.to_string(),
        unit_decimals: used_units,
        rows,
        summary_legs,
        fa_wire_bytes: wire_bytes,
        batch_digest: Digest32([0; 32]),
    };
    batch.batch_digest = compute_batch_digest(&batch);
    Ok(Some(batch))
}

fn encode_leaf_payload(
    key: &LegKey,
    ledger_batch_digest: &Digest32,
    movement_id: &str,
    line_seq: u32,
    amount_minor: i128,
) -> Vec<u8> {
    let mut enc = Encoder::new_frame(*b"PSTL", 1);
    enc.put_fixed(LEAF_DOMAIN_TAG);
    encode_leg_key(&mut enc, key);
    enc.put_fixed(ledger_batch_digest.as_bytes());
    enc.put_str(movement_id);
    enc.put_u32(line_seq);
    enc.put_i128(amount_minor);
    enc.finish()
}

fn encode_leg_key(enc: &mut Encoder, key: &LegKey) {
    enc.put_str(&key.account);
    enc.put_u8(key.side.tag());
    enc.put_str(&key.unit);
    enc.put_u32(key.dimensions.len() as u32);
    for d in &key.dimensions {
        enc.put_u32(d.kind_id);
        enc.put_str(&d.key);
        enc.put_str(&d.value);
    }
}

fn decode_leg_key(dec: &mut Decoder<'_>) -> Result<LegKey, Refusal> {
    let account = dec.get_str(64).map_err(codec_err)?.to_string();
    let side = PostingSide::from_tag(dec.get_u8().map_err(codec_err)?)?;
    let unit = dec.get_str(16).map_err(codec_err)?.to_string();
    let dim_count = dec.get_u32().map_err(codec_err)? as usize;
    if dim_count > MAX_DIMENSIONS_PER_LEG {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("dimension count {dim_count} exceeds max {MAX_DIMENSIONS_PER_LEG}"),
        ));
    }
    let mut dimensions = Vec::with_capacity(dim_count);
    for _ in 0..dim_count {
        let kind_id = dec.get_u32().map_err(codec_err)?;
        let key = dec.get_str(64).map_err(codec_err)?.to_string();
        let value = dec.get_str(64).map_err(codec_err)?.to_string();
        dimensions.push(DimensionTag {
            kind_id,
            key,
            value,
        });
    }
    Ok(LegKey {
        account,
        side,
        unit,
        dimensions,
    })
}

fn encode_batch_body(enc: &mut Encoder, batch: &FoldedBatch) {
    enc.put_str(&batch.idempotency_key);
    enc.put_str(&batch.feed);
    enc.put_str(&batch.batch_key);
    enc.put_str(&batch.effective_date);
    enc.put_str(&batch.split_label);

    enc.put_u32(batch.unit_decimals.len() as u32);
    for (u, &scale) in &batch.unit_decimals {
        enc.put_str(u);
        enc.put_u8(scale);
    }

    enc.put_u32(batch.rows.len() as u32);
    for row in &batch.rows {
        enc.put_fixed(row.source_digest.as_bytes());
        encode_leg_key(enc, &row.key);
        enc.put_i128(row.amount_minor);
        enc.put_u32(row.leaf_proofs.len() as u32);
        for lp in &row.leaf_proofs {
            enc.put_u64(lp.leaf_index);
            enc.put_u64(lp.tree_size);
            enc.put_fixed(lp.ledger_batch_digest.as_bytes());
            enc.put_str(&lp.movement_id);
            enc.put_u32(lp.line_seq);
            enc.put_i128(lp.amount_minor);
            enc.put_u32(lp.proof_path.len() as u32);
            for h in &lp.proof_path {
                enc.put_fixed(h.as_bytes());
            }
        }
    }

    enc.put_u32(batch.summary_legs.len() as u32);
    for leg in &batch.summary_legs {
        encode_leg_key(enc, &leg.key);
        enc.put_i128(leg.amount_minor);
    }

    enc.put_u64(batch.fa_wire_bytes as u64);
}

fn compute_batch_digest(batch: &FoldedBatch) -> Digest32 {
    let mut enc = Encoder::new_frame(FMT_POST_1_TAG, FMT_POST_1_VERSION);
    encode_batch_body(&mut enc, batch);
    blake3_hash(&enc.finish())
}

fn validate_leg_key(key: &LegKey, unit_decimals: &BTreeMap<String, u8>) -> Result<(), Refusal> {
    validate_fa_ident(&key.account, 64, "account")?;
    if !unit_decimals.contains_key(&key.unit) {
        return Err(Refusal::new(
            RefusalCode::UndeclaredUnitBasisOrTz107,
            format!("unit '{}' is not declared in unit_decimals", key.unit),
        ));
    }
    if key.dimensions.len() > MAX_DIMENSIONS_PER_LEG {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "leg has {} dimensions, exceeding max {MAX_DIMENSIONS_PER_LEG}",
                key.dimensions.len()
            ),
        ));
    }
    if key
        .dimensions
        .windows(2)
        .any(|pair| pair[0].kind_id >= pair[1].kind_id)
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            "leg dimensions must be strictly ascending by kind_id",
        ));
    }
    for d in &key.dimensions {
        validate_fa_ident(&d.key, 64, "dimension.key")?;
        validate_fa_ident(&d.value, 64, "dimension.value")?;
    }
    Ok(())
}

fn validate_fa_ident(value: &str, max_len: usize, label: &str) -> Result<(), Refusal> {
    if value.is_empty()
        || value.len() > max_len
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b))
    {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!(
                "invalid {label} '{value}': must be 1..={max_len} ASCII bytes in [A-Za-z0-9._:/-]"
            ),
        ));
    }
    Ok(())
}

fn validate_iso_date(date: &str) -> Result<(), Refusal> {
    let b = date.as_bytes();
    let ok = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit);
    if !ok {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("invalid effective_date '{date}': expected YYYY-MM-DD"),
        ));
    }
    let year: u16 = date[0..4].parse().unwrap_or(0);
    let month: u8 = date[5..7].parse().unwrap_or(0);
    let day: u8 = date[8..10].parse().unwrap_or(0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            let leap =
                (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
            if leap { 29 } else { 28 }
        }
        _ => 0,
    };
    if max_day == 0 || !(1..=max_day).contains(&day) {
        return Err(Refusal::new(
            RefusalCode::OutsidePhysicalDomain109,
            format!("effective_date '{date}' is not a valid calendar date"),
        ));
    }
    Ok(())
}

fn codec_err(err: impl core::fmt::Display) -> Refusal {
    Refusal::new(
        RefusalCode::DigestMismatch505,
        format!("FMT-POST-1 decode failed: {err}"),
    )
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(&mut out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use fmine_core::hash::sha256;
    use fmine_core::rand::{PhiloxStream, RngKey};

    fn usd_request(granularity: FoldGranularity) -> FoldSlotRequest {
        FoldSlotRequest {
            book_id: "BK-SYN".to_string(),
            slot_kind: "extsub".to_string(),
            site_id: "SITE-01".to_string(),
            family_or_step: "ore".to_string(),
            period: "2027-03".to_string(),
            generation: 0,
            effective_date: "2027-03-31".to_string(),
            feed: "fmine/metalacct".to_string(),
            unit_decimals: BTreeMap::from([("USD".to_string(), 2)]),
            granularity,
        }
    }

    fn balanced_pair(
        id: &str,
        cc: &str,
        prod: &str,
        debit_acct: &str,
        credit_acct: &str,
        amount_minor: i128,
        dims: Vec<DimensionTag>,
    ) -> SourceMovement {
        let d = sha256(format!("batch:{id}").as_bytes());
        SourceMovement {
            movement_id: id.to_string(),
            cost_center: cc.to_string(),
            product: prod.to_string(),
            lines: vec![
                SourceLine {
                    ledger_batch_digest: d,
                    line_seq: 0,
                    account: debit_acct.to_string(),
                    side: PostingSide::Debit,
                    unit: "USD".to_string(),
                    amount_minor,
                    dimensions: dims.clone(),
                },
                SourceLine {
                    ledger_batch_digest: d,
                    line_seq: 1,
                    account: credit_acct.to_string(),
                    side: PostingSide::Credit,
                    unit: "USD".to_string(),
                    amount_minor,
                    dimensions: dims,
                },
            ],
        }
    }

    #[test]
    fn test_per_slice_rows_keep_batch_local_sequences_distinct() {
        let req = usd_request(FoldGranularity::PerMovementSlice);
        let mut movement = balanced_pair("first", "CC1", "AU", "1410", "1000", 40, vec![]);
        let second = balanced_pair("second", "CC1", "AU", "1410", "1000", 60, vec![]);
        movement.lines.extend(second.lines);

        let folded = fold_slot(&req, std::slice::from_ref(&movement)).expect("balanced slices");
        let batch = &folded.batches[0];
        assert_eq!(batch.rows.len(), 4);
        let sources: BTreeSet<_> = batch
            .rows
            .iter()
            .map(|row| {
                assert_eq!(row.leaf_proofs.len(), 1);
                let proof = &row.leaf_proofs[0];
                (
                    proof.ledger_batch_digest,
                    proof.line_seq,
                    proof.amount_minor,
                )
            })
            .collect();
        assert_eq!(
            sources,
            movement
                .lines
                .iter()
                .map(|line| (line.ledger_batch_digest, line.line_seq, line.amount_minor))
                .collect()
        );
        assert_eq!(batch.summary_legs.len(), 2);
        assert!(batch.summary_legs.iter().all(|leg| leg.amount_minor == 100));
        let frame = encode_fmt_post_1(batch).expect("encode");
        assert_eq!(&decode_fmt_post_1(&frame).expect("decode"), batch);

        movement.lines.reverse();
        assert_eq!(fold_slot(&req, &[movement]).expect("reverse lines"), folded);
    }

    #[test]
    fn test_workpaper_rejects_source_line_repeated_across_rows() {
        let req = usd_request(FoldGranularity::PerMovementSlice);
        let movement = balanced_pair("first", "CC1", "AU", "1410", "1000", 40, vec![]);
        let folded = fold_slot(&req, &[movement]).expect("balanced slices");
        let mut batch = folded.batches[0].clone();
        let original = batch.rows[0].leaf_proofs[0].clone();
        let repeated_row = &mut batch.rows[1];
        let repeated = &mut repeated_row.leaf_proofs[0];
        repeated.line_seq = original.line_seq;
        repeated_row.source_digest = leaf_hash(&encode_leaf_payload(
            &repeated_row.key,
            &repeated.ledger_batch_digest,
            &repeated.movement_id,
            repeated.line_seq,
            repeated.amount_minor,
        ));
        batch.rows.sort_by_key(|row| row.source_digest);
        batch.batch_digest = compute_batch_digest(&batch);

        let mut enc = Encoder::new_frame(FMT_POST_1_TAG, FMT_POST_1_VERSION);
        encode_batch_body(&mut enc, &batch);
        enc.put_fixed(batch.batch_digest.as_bytes());
        let frame = enc.finish();
        for result in [
            verify_folded_batch(&batch).map(|_| ()),
            decode_fmt_post_1(&frame).map(|_| ()),
        ] {
            let err = result.expect_err("the same ledger line cannot support two detail rows");
            assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
            assert!(err.what.contains("already occurs in another detail row"));
        }
    }

    #[test]
    fn test_workpaper_encoding_refuses_out_of_bounds_metadata() {
        let req = usd_request(FoldGranularity::AggregateByBucket);
        let movement = balanced_pair("first", "CC1", "AU", "1410", "1000", 125, vec![]);
        let batch = fold_slot(&req, &[movement]).unwrap().batches.remove(0);

        let mut oversized = batch.clone();
        oversized.split_label = "x".repeat(MAX_SPLIT_LABEL_BYTES + 1);
        oversized.batch_digest = compute_batch_digest(&oversized);
        let err = encode_fmt_post_1(&oversized).expect_err("decoder bounds must hold on encode");
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());

        let mut invalid_scale = batch;
        invalid_scale.unit_decimals.insert("USD".into(), 13);
        invalid_scale.batch_digest = compute_batch_digest(&invalid_scale);
        let err = encode_fmt_post_1(&invalid_scale).expect_err("unsupported currency scale");
        assert_eq!(err.code, RefusalCode::UndeclaredUnitBasisOrTz107.as_str());
    }

    #[test]
    fn test_split_capacity_counts_proofs_and_keeps_whole_movements() {
        let req = usd_request(FoldGranularity::AggregateByBucket);
        let mut bulk = balanced_pair("bulk", "CC1", "AU", "1410", "1000", 1, vec![]);
        let next = balanced_pair("next", "CC1", "AU", "1410", "1000", 1, vec![]);
        bulk.lines[1].amount_minor = i128::try_from(MAX_PROOFS_PER_ROW).unwrap();
        let debit = bulk.lines[0].clone();
        bulk.lines
            .extend((2..=MAX_PROOFS_PER_ROW).map(|sequence| SourceLine {
                line_seq: u32::try_from(sequence).unwrap(),
                ..debit.clone()
            }));
        let movements = [bulk, next];
        validate_movements(&req, &movements).expect("both movements balance");

        let [bulk, next] = movements.each_ref();
        let key = split_idempotency_key(&req, 0).expect("split key");
        let BatchRows::Fits { groups, .. } = group_bounded_rows(&req, &key, &[bulk]) else {
            panic!("exact proof count should fit");
        };
        assert_eq!(groups.len(), 2);
        assert_eq!(
            groups.values().map(Vec::len).max(),
            Some(MAX_PROOFS_PER_ROW)
        );
        assert_eq!(fitting_split_prefix(&req, 0, &[bulk, next]).unwrap(), 1);
        assert_eq!(fitting_split_prefix(&req, 1, &[next]).unwrap(), 1);
    }

    #[test]
    fn test_exact_fa_wire_bytes_matches_int_fa_001_empirical_measurement() {
        // FACT (docs/delivery/INT-FA-001.md, FA-ACC-04):
        // feed = "f" (1 B), batch_key = "k110" (4 B), 110 zero-dim rows => 8,098 bytes (accepted);
        // 112 zero-dim rows => 8,244 bytes (> 8,192 B, refused with FA-REF-192);
        // 128 zero-dim rows => 9,412 bytes (> 8,192 B, refused with FA-REF-192).
        assert_eq!(
            fa_external_detail_wire_bytes("f", "k110", vec![0; 110]),
            8_098
        );
        assert!(fa_external_detail_wire_bytes("f", "k110", vec![0; 110]) <= MAX_DETAIL_BYTES);
        assert_eq!(
            fa_external_detail_wire_bytes("f", "k112", vec![0; 112]),
            8_244
        );
        assert!(fa_external_detail_wire_bytes("f", "k112", vec![0; 112]) > MAX_DETAIL_BYTES);
        assert_eq!(
            fa_external_detail_wire_bytes("f", "k128", vec![0; 128]),
            9_412
        );
    }

    #[test]
    fn test_fa_acc_04_accepts_bounded_refuses_129_rows_oversize_wire_and_non_folding_summary() {
        // 55 balanced pairs => 110 per-slice rows folding into 2 summary legs, <= 8,192 B.
        let mut req = usd_request(FoldGranularity::PerMovementSlice);
        req.feed = "f".to_string();
        req.book_id = "BK".to_string();
        req.site_id = "S1".to_string();
        req.family_or_step = "o".to_string();
        req.period = "2703".to_string();

        let moves_54: Vec<SourceMovement> = (0..54)
            .map(|i| {
                balanced_pair(
                    &format!("m{i:03}"),
                    "CC1",
                    "AU",
                    "1410",
                    "1000",
                    1_000,
                    vec![],
                )
            })
            .collect();
        let res = fold_slot(&req, &moves_54).expect("108 rows fits under 8 KiB");
        assert!(!res.was_split);
        assert_eq!(res.batches.len(), 1);
        let batch = &res.batches[0];
        assert_eq!(batch.rows.len(), 108);
        assert_eq!(batch.summary_legs.len(), 2);
        assert!(batch.fa_wire_bytes <= MAX_DETAIL_BYTES);
        verify_folded_batch(batch).expect("valid batch verifies");

        // Round-trip canonical FMT-POST-1 binary frame + FA JSON rendering.
        let encoded = encode_fmt_post_1(batch).expect("encode FMT-POST-1");
        let decoded = decode_fmt_post_1(&encoded).expect("decode FMT-POST-1");
        assert_eq!(&decoded, batch);
        let fa_json = batch.to_fa_subledger_json().expect("fa subledger json");
        assert!(fa_json.contains("\"amount\":\"10.00 USD\""));
        assert!(fa_json.contains("\"feed\":\"f\""));

        // Negative 1 (FA-ACC-04): non-folding summary (+1 minor unit tamper on summary leg).
        let mut bad_summary = batch.clone();
        bad_summary.summary_legs[0].amount_minor += 1;
        bad_summary.batch_digest = compute_batch_digest(&bad_summary);
        let err = verify_folded_batch(&bad_summary).expect_err("non-folding summary must refuse");
        assert_eq!(err.code, RefusalCode::Conservation101.as_str());

        // Negative 2 (FA-ACC-04): 129 rows refused cleanly.
        let mut too_many_rows = batch.clone();
        while too_many_rows.rows.len() < 129 {
            let mut extra = batch.rows[0].clone();
            extra.source_digest = sha256(format!("extra:{}", too_many_rows.rows.len()).as_bytes());
            too_many_rows.rows.push(extra);
        }
        let err129 = verify_folded_batch(&too_many_rows).expect_err("129 rows must refuse");
        assert_eq!(err129.code, RefusalCode::OutsidePhysicalDomain109.as_str());

        // Negative 3 (PO-BULL-3): 1-bit tamper in an RFC 6962 inclusion proof fails verification.
        let mut bad_proof = batch.clone();
        bad_proof.rows[0].leaf_proofs[0].amount_minor += 1;
        bad_proof.batch_digest = compute_batch_digest(&bad_proof);
        let err_proof =
            verify_folded_batch(&bad_proof).expect_err("tampered leaf proof must refuse");
        assert_eq!(err_proof.code, RefusalCode::DigestMismatch505.as_str());

        // Negative 4 (INV-005): unbalanced input movement refused with zero plugs.
        let mut bad_move = balanced_pair("unbal", "CC1", "AU", "1410", "1000", 1_000, vec![]);
        bad_move.lines[1].amount_minor = 999;
        let err_unbal = fold_slot(&req, &[bad_move]).expect_err("unbalanced movement must refuse");
        assert_eq!(err_unbal.code, RefusalCode::Conservation101.as_str());
    }

    #[test]
    fn test_overflow_splits_by_cost_center_then_product_then_balanced_chunks_and_conserves_totals()
    {
        let req = usd_request(FoldGranularity::AggregateByBucket);

        // 1. 20 distinct accounts across 2 cost centers => 40 legs (> 32) -> splits cleanly by cost_center!
        let mut cc_moves = Vec::new();
        for i in 0..10u32 {
            cc_moves.push(balanced_pair(
                &format!("ccA_{i:02}"),
                "CC-MINE",
                "AU",
                &format!("14{i:02}"),
                &format!("51{i:02}"),
                25_000,
                vec![],
            ));
            cc_moves.push(balanced_pair(
                &format!("ccB_{i:02}"),
                "CC-MILL",
                "AU",
                &format!("15{i:02}"),
                &format!("52{i:02}"),
                30_000,
                vec![],
            ));
        }
        let split_cc = fold_slot(&req, &cc_moves).expect("split by cost_center");
        assert!(split_cc.was_split);
        assert_eq!(split_cc.batches.len(), 2);
        assert_eq!(split_cc.batches[0].split_label, "cc:CC-MILL");
        assert_eq!(split_cc.batches[1].split_label, "cc:CC-MINE");
        assert_eq!(split_cc.batches[0].summary_legs.len(), 20);
        assert_eq!(split_cc.batches[1].summary_legs.len(), 20);

        // 2. Same cost_center, 2 products totaling 40 legs => splits cleanly by product!
        let mut prod_moves = Vec::new();
        for i in 0..10u32 {
            prod_moves.push(balanced_pair(
                &format!("pAU_{i:02}"),
                "CC-MINE",
                "AU",
                &format!("14{i:02}"),
                &format!("51{i:02}"),
                10_000,
                vec![],
            ));
            prod_moves.push(balanced_pair(
                &format!("pCU_{i:02}"),
                "CC-MINE",
                "CU",
                &format!("15{i:02}"),
                &format!("52{i:02}"),
                12_000,
                vec![],
            ));
        }
        let split_prod = fold_slot(&req, &prod_moves).expect("split by product");
        assert!(split_prod.was_split);
        assert_eq!(split_prod.batches.len(), 2);
        assert_eq!(split_prod.batches[0].split_label, "cc:CC-MINE/prod:AU");
        assert_eq!(split_prod.batches[1].split_label, "cc:CC-MINE/prod:CU");

        // 3. Single (cost_center, product) with 65 balanced per-slice pairs (130 rows > 128 & > 8 KiB)
        //    splits cleanly into balanced sub-chunks all <= 8,192 B and <= 128 rows!
        let slice_req = usd_request(FoldGranularity::PerMovementSlice);
        let many: Vec<SourceMovement> = (0..65)
            .map(|i| {
                balanced_pair(
                    &format!("sl_{i:03}"),
                    "CC1",
                    "AU",
                    "1410",
                    "1000",
                    500,
                    vec![],
                )
            })
            .collect();
        let split_chunks = fold_slot(&slice_req, &many).expect("split 130 rows under 8 KiB");
        assert!(split_chunks.was_split);
        assert!(split_chunks.batches.len() >= 2);
        for b in &split_chunks.batches {
            assert!(b.rows.len() <= MAX_DETAIL_ROWS);
            assert!(b.summary_legs.len() <= MAX_SUMMARY_LEGS);
            assert!(b.fa_wire_bytes <= MAX_DETAIL_BYTES);
            verify_folded_batch(b).expect("split chunk verifies");
        }
        let total_debit: i128 = split_chunks
            .total_folded_by_leg
            .iter()
            .filter(|(k, _)| k.side == PostingSide::Debit)
            .map(|(_, &v)| v)
            .sum();
        assert_eq!(total_debit, 65 * 500);

        // 4. Indivisible atomic movement with 34 legs (> 32) refuses cleanly instead of splitting legs.
        let d = sha256(b"giant_atomic");
        let mut giant_lines = Vec::new();
        for i in 0..17u32 {
            giant_lines.push(SourceLine {
                ledger_batch_digest: d,
                line_seq: 2 * i,
                account: format!("14{i:02}"),
                side: PostingSide::Debit,
                unit: "USD".to_string(),
                amount_minor: 100,
                dimensions: vec![],
            });
            giant_lines.push(SourceLine {
                ledger_batch_digest: d,
                line_seq: 2 * i + 1,
                account: format!("51{i:02}"),
                side: PostingSide::Credit,
                unit: "USD".to_string(),
                amount_minor: 100,
                dimensions: vec![],
            });
        }
        let giant = SourceMovement {
            movement_id: "atomic_34_legs".to_string(),
            cost_center: "CC1".to_string(),
            product: "AU".to_string(),
            lines: giant_lines,
        };
        let err = fold_slot(&req, &[giant]).expect_err("indivisible 34-leg movement must refuse");
        assert_eq!(
            err.code,
            RefusalCode::NumericalCertificateFailed207.as_str()
        );
    }

    #[test]
    fn test_split_batches_count_the_final_key_at_the_fa_wire_limit() {
        let mut req = usd_request(FoldGranularity::PerMovementSlice);
        req.generation = u32::MAX;
        req.feed = "f".repeat(44);
        let moves: Vec<_> = (0..56)
            .map(|i| {
                balanced_pair(
                    &format!("wire_{i:02}"),
                    "CC1",
                    "AU",
                    "1410",
                    "1000",
                    500,
                    vec![],
                )
            })
            .collect();

        let at_limit = fold_slot(&req, &moves).expect("the first part fits exactly");
        assert_eq!(at_limit.batches.len(), 2);
        assert_eq!(at_limit.batches[0].rows.len(), 110);
        assert_eq!(at_limit.batches[0].fa_wire_bytes, MAX_DETAIL_BYTES);
        assert_eq!(at_limit.batches[1].rows.len(), 2);

        req.feed.push('f');
        let over_limit = fold_slot(&req, &moves).expect("move a whole pair to the next part");
        assert_eq!(over_limit.batches.len(), 2);
        assert_eq!(over_limit.batches[0].rows.len(), 108);
        assert_eq!(over_limit.batches[1].rows.len(), 4);
        assert_eq!(over_limit.total_folded_by_leg, at_limit.total_folded_by_leg);
        for batch in &over_limit.batches {
            verify_folded_batch(batch).expect("both split batches remain valid");
        }
    }

    #[test]
    fn test_po_bull_3_200_seeded_philox_months_preserve_bounds_mmr_proofs_and_conservation() {
        let accounts_dr = [
            "1410", "1420", "1430", "1440", "1450", "1460", "1470", "1480",
        ];
        let accounts_cr = [
            "5110", "5120", "5130", "5140", "5150", "5160", "5170", "5180",
        ];
        let ccs = ["CC-PIT", "CC-UG", "CC-MILL"];
        let prods = ["AU", "CU", "AG"];

        for seed in 0..200u64 {
            let mut rng = PhiloxStream::new(RngKey {
                seed_root: 0xBD217_u64.wrapping_add(seed),
                partition: 0x217,
                domain: 13,
                var_group: 0,
                realization: 0,
                brick: 0,
            });
            let gran = if seed.is_multiple_of(2) {
                FoldGranularity::AggregateByBucket
            } else {
                FoldGranularity::PerMovementSlice
            };
            let req = usd_request(gran);
            let n_moves = 1 + (rng.next_u64() % 45) as usize;
            let mut moves = Vec::with_capacity(n_moves);
            for m_idx in 0..n_moves {
                let cc = ccs[(rng.next_u64() as usize) % ccs.len()];
                let prod = prods[(rng.next_u64() as usize) % prods.len()];
                let dr = accounts_dr[(rng.next_u64() as usize) % accounts_dr.len()];
                let cr = accounts_cr[(rng.next_u64() as usize) % accounts_cr.len()];
                let amt = 1 + (rng.next_u64() % 1_000_000) as i128;
                let dims = if rng.next_u64().is_multiple_of(3) {
                    vec![DimensionTag {
                        kind_id: 1,
                        key: "cost_center".to_string(),
                        value: cc.to_string(),
                    }]
                } else {
                    vec![]
                };
                moves.push(balanced_pair(
                    &format!("s{seed:03}_m{m_idx:03}"),
                    cc,
                    prod,
                    dr,
                    cr,
                    amt,
                    dims,
                ));
            }

            let res = fold_slot(&req, &moves).expect("seeded fold must succeed");
            // Determinism check: reverse input order produces byte-identical batches!
            let mut reversed = moves.clone();
            reversed.reverse();
            let res_rev = fold_slot(&req, &reversed).expect("reversed fold must succeed");
            assert_eq!(res.batches, res_rev.batches);
            assert_eq!(res.total_folded_by_leg, res_rev.total_folded_by_leg);

            let mut recomposed: BTreeMap<LegKey, i128> = BTreeMap::new();
            for b in &res.batches {
                assert!(b.rows.len() <= MAX_DETAIL_ROWS);
                assert!(b.summary_legs.len() <= MAX_SUMMARY_LEGS);
                assert!(b.fa_wire_bytes <= MAX_DETAIL_BYTES);
                let encoded = encode_fmt_post_1(b).expect("encode");
                let decoded = decode_fmt_post_1(&encoded).expect("decode");
                assert_eq!(&decoded, b);
                for leg in &b.summary_legs {
                    *recomposed.entry(leg.key.clone()).or_insert(0) += leg.amount_minor;
                }
            }
            assert_eq!(recomposed, sum_movements_by_leg(&moves).expect("sum"));
        }
    }

    #[test]
    fn test_idempotency_key_grammar_and_64_byte_cap() {
        let k0 = build_idempotency_key("BK-USD-IFRS", "extsub", "SITE-NV01", "ore", "2027-03", 0)
            .expect("valid plan §21.3.4 example key");
        assert_eq!(k0, "fmine1:BK-USD-IFRS:extsub:SITE-NV01:ore:2027-03:g0");
        assert!(k0.len() <= FA_MAX_IDEMPOTENCY_KEY_BYTES);

        let k1 = build_idempotency_key("BK-USD-IFRS", "extsub", "SITE-NV01", "ore", "2027-03", 1)
            .expect("g1");
        assert_ne!(k0, k1);

        let err = build_idempotency_key("BK-USD-IFRS", "bogus", "SITE-NV01", "ore", "2027-03", 0)
            .expect_err("invalid slot_kind");
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());

        let err_long = build_idempotency_key(
            "BK-VERY-LONG-BOOK-NAME-IFRS",
            "extsub",
            "SITE-LONGSITENAME",
            "absorption_cost",
            "2027-P03",
            0,
        )
        .expect_err("key > 64 bytes");
        assert_eq!(
            err_long.code,
            RefusalCode::OutsidePhysicalDomain109.as_str()
        );

        for (book, site, family, period) in [
            ("BK:USD", "SITE-NV01", "ore", "2027-03"),
            ("BK-USD", "SITE:NV01", "ore", "2027-03"),
            ("BK-USD", "SITE", "NV01:ore", "2027-03"),
            ("BK-USD", "SITE-NV01", "ore", "2027:03"),
            ("BK-USD", "SITE-NV01", "ore.p0", "2027-03"),
        ] {
            let err = build_idempotency_key(book, "extsub", site, family, period, 0)
                .expect_err("ambiguous base slot key must refuse");
            assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());
        }
    }

    #[test]
    fn test_fa_subledger_json_emits_entity_party_and_refuses_unsupported_dimensions() {
        let req = usd_request(FoldGranularity::AggregateByBucket);
        let with_ep = balanced_pair(
            "m_ep",
            "CC1",
            "AU",
            "1410",
            "1000",
            5_000,
            vec![
                DimensionTag {
                    kind_id: 1,
                    key: "entity".to_string(),
                    value: "SYN1".to_string(),
                },
                DimensionTag {
                    kind_id: FA_PARTY_DIMENSION,
                    key: "party".to_string(),
                    value: "SMELTER-A".to_string(),
                },
            ],
        );
        let folded_ep = fold_slot(&req, std::slice::from_ref(&with_ep)).expect("fold entity+party");
        let json = folded_ep.batches[0]
            .to_fa_subledger_json()
            .expect("entity+party serializes to FA subledger JSON");
        assert!(json.contains("\"entity\":\"SYN1\""));
        assert!(json.contains("\"party\":\"SMELTER-A\""));
        assert!(!json.contains("\"dimensions\""));

        let mut mistyped = with_ep;
        for line in &mut mistyped.lines {
            line.dimensions[1].kind_id = 2;
        }
        let mistyped = fold_slot(&req, &[mistyped]).expect("FMT-POST-1 preserves local IDs");
        let err = mistyped.batches[0]
            .to_fa_subledger_json()
            .expect_err("FA's fixed party ID must agree with the folded leg");
        assert_eq!(err.code, RefusalCode::UndeclaredUnitBasisOrTz107.as_str());

        let with_custom = balanced_pair(
            "m_cc",
            "CC1",
            "AU",
            "1410",
            "1000",
            5_000,
            vec![DimensionTag {
                kind_id: 3,
                key: "cost_center".to_string(),
                value: "CC1".to_string(),
            }],
        );
        let folded_custom = fold_slot(&req, &[with_custom]).expect("fold custom dim in FMT-POST-1");
        let err = folded_custom.batches[0]
            .to_fa_subledger_json()
            .expect_err("non-entity/party dimension must refuse fail-closed in FA JSON");
        assert_eq!(err.code, RefusalCode::UndeclaredUnitBasisOrTz107.as_str());

        // Invalid non-leap calendar date refuses fail-closed.
        let mut bad_date_req = req;
        bad_date_req.effective_date = "2027-02-29".to_string();
        let m = balanced_pair("m_d", "CC1", "AU", "1410", "1000", 1_000, vec![]);
        let err_date = fold_slot(&bad_date_req, &[m]).expect_err("2027-02-29 must refuse");
        assert_eq!(
            err_date.code,
            RefusalCode::OutsidePhysicalDomain109.as_str()
        );
    }

    #[test]
    fn test_fmt_post_1_rejects_oom_counts_and_non_canonical_unit_order() {
        // 1. Out-of-order unit_decimals keys must be refused before accepting non-canonical wire bytes.
        let mut enc = Encoder::new_frame(FMT_POST_1_TAG, FMT_POST_1_VERSION);
        enc.put_str("fmine1:BK:post:SYN1:2027-P01:g0");
        enc.put_str("bullion");
        enc.put_str("b0");
        enc.put_str("2027-01-31");
        enc.put_str("split0");
        enc.put_u32(2);
        enc.put_str("USD");
        enc.put_u8(2);
        enc.put_str("CAD");
        enc.put_u8(2);
        enc.put_u32(1);
        let err = decode_fmt_post_1(&enc.finish()).expect_err("unsorted units must refuse");
        assert_eq!(err.code, RefusalCode::OutsidePhysicalDomain109.as_str());

        // 2. Hostile short frame claiming MAX_PROOFS_PER_ROW refuses before reserving.
        let mut enc = Encoder::new_frame(FMT_POST_1_TAG, FMT_POST_1_VERSION);
        enc.put_str("fmine1:BK:post:SYN1:2027-P01:g0");
        enc.put_str("bullion");
        enc.put_str("b0");
        enc.put_str("2027-01-31");
        enc.put_str("split0");
        enc.put_u32(1);
        enc.put_str("USD");
        enc.put_u8(2);
        enc.put_u32(1); // row_count = 1
        enc.put_fixed(&[0x11; 32]); // source_digest
        enc.put_str("1000"); // account
        enc.put_u8(PostingSide::Debit.tag()); // side
        enc.put_str("USD"); // unit
        enc.put_u32(0); // dimensions
        enc.put_i128(100); // amount_minor
        enc.put_u32(MAX_PROOFS_PER_ROW as u32);
        let err = decode_fmt_post_1(&enc.finish()).expect_err("truncated proof_count must refuse");
        assert_eq!(err.code, RefusalCode::DigestMismatch505.as_str());
        assert!(err.what.contains("leaf proof count exceeds remaining"));
    }
}
