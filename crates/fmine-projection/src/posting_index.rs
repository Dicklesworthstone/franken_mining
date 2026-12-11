//! Physically wall-isolated, log-structured inverted posting index backed by immutable
//! `FMT-POSTIDX-1` runs (`NB-20.3`, `INV-007`, plan §27.4 & §31.1).
//! Determinism: BitwisePortable (ASCII tokenization, ordered `BTreeMap`/`BTreeSet` structures,
//! `fmine_core::det::ln` for BM25 IDF, and `FMT-POSTIDX-1` Elias–Fano/Roaring codecs).
//!
//! Each distinct [`Confidentiality`] wall owns an isolated directory `<root>/wall_<blake3>/`
//! containing its own immutable `FMT-POSTIDX-1` runs, tombstone log, and atomic generation
//! manifest. No dictionary, term count, or document count is ever shared across walls, ensuring
//! strict non-interference and zero BM25/IDF leakage (`INV-007`, `PO-SEC-1`, `PO-SEC-2`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use fmine_array::postidx::{PostingList, PostingRun, TermPosting};
use fmine_claim::Confidentiality;
use fmine_core::codec::{Decoder, Encoder};
use fmine_core::det::ln;
use fmine_core::hash::{Digest32, blake3_hash};
use fmine_evidence::{Refusal, RefusalCode};

/// Default in-memory document flush threshold (bounded RAM streaming into `FMT-POSTIDX-1` runs).
pub const DEFAULT_FLUSH_THRESHOLD_DOCS: usize = 100_000;

const MANIFEST_TAG: [u8; 4] = *b"PMAN";
const MANIFEST_VERSION: u16 = 1;
const BM25_K1: f64 = 1.2;
const BM25_B: f64 = 0.75;

fn refuse_io(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::InputMissingOrUnreadable506, detail)
}

fn refuse_integrity(detail: impl Into<String>) -> Refusal {
    Refusal::new(RefusalCode::DigestMismatch505, detail)
}

/// Canonical deterministic scope key for a [`Confidentiality`] wall.
#[must_use]
pub fn canonical_wall_tag(scope: &Confidentiality) -> String {
    if scope.is_public() {
        return "public".to_string();
    }
    let mut parts = vec!["internal".to_string()];
    let ventures: Vec<&str> = scope.ventures().map(|v| v.as_str()).collect();
    for v in ventures {
        parts.push(format!("venture:{v}"));
    }
    let walls: Vec<&str> = scope.walls().map(|w| w.as_str()).collect();
    for w in walls {
        parts.push(format!("mnpi:{w}"));
    }
    parts.join("|")
}

/// Deterministic lowercase ASCII alphanumeric tokenizer (`BitwisePortable`, zero locale state).
#[must_use]
pub fn tokenize_ascii(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            cur.push(ch.to_ascii_lowercase());
        } else if !cur.is_empty() {
            if cur.len() <= fmine_array::postidx::MAX_TERM_BYTES {
                tokens.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if !cur.is_empty() && cur.len() <= fmine_array::postidx::MAX_TERM_BYTES {
        tokens.push(cur);
    }
    tokens
}

/// One scored document hit returned by [`WallPostingIndex`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PostingHit {
    pub doc_id: u32,
    pub score: f64,
}

/// Envelope returned by [`WallPostingIndex::search_and`] and [`WallPostingIndex::search_or`].
#[derive(Debug, Clone, PartialEq)]
pub struct PostingSearchResponse {
    wall_tag: String,
    hits: Vec<PostingHit>,
    total_hits: u64,
    live_docs: u64,
    garbage_docs: u64,
    wall_merkle_root: Digest32,
}

impl PostingSearchResponse {
    /// Canonical wall tag answered from.
    #[must_use]
    pub fn wall_tag(&self) -> &str {
        &self.wall_tag
    }

    /// Top scored hits ordered deterministically by `(-score, doc_id)`.
    #[must_use]
    pub fn hits(&self) -> &[PostingHit] {
        &self.hits
    }

    /// Exact count of live matching documents in this wall.
    #[must_use]
    pub const fn total_hits(&self) -> u64 {
        self.total_hits
    }

    /// Count of live (non-tombstoned) documents in this wall.
    #[must_use]
    pub const fn live_docs(&self) -> u64 {
        self.live_docs
    }

    /// Count of superseded/deleted tombstone entries pending compaction.
    #[must_use]
    pub const fn garbage_docs(&self) -> u64 {
        self.garbage_docs
    }

    /// BLAKE3 Merkle root over all active immutable runs and tombstones in this wall.
    #[must_use]
    pub const fn wall_merkle_root(&self) -> Digest32 {
        self.wall_merkle_root
    }

    /// INV-002: projection read envelopes never make a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: projection read envelopes never authorize operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: projection read envelopes never constitute geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: projection read envelopes never assert regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

/// Structured report emitted by [`WallPostingIndex::compact`].
#[derive(Debug, Clone, PartialEq)]
pub struct WallCompactionReport {
    pub wall_tag: String,
    pub generation: u64,
    pub runs_merged: usize,
    pub live_docs: u64,
    pub garbage_before: u64,
    pub garbage_after: u64,
    pub index_garbage_ratio_before: f64,
    pub index_garbage_ratio_after: f64,
    pub merkle_root: Digest32,
}

impl WallCompactionReport {
    /// Deterministic JSONL telemetry line matching `NB-20.3` schema.
    #[must_use]
    pub fn to_jsonl(&self) -> String {
        format!(
            "{{\"phase\":\"compact\",\"wall\":\"{}\",\"segments\":{},\"rows\":{},\"index_garbage_before\":{},\"index_garbage_after\":{},\"merkle_root\":\"{}\",\"verdict\":\"PASS\"}}",
            self.wall_tag,
            self.runs_merged,
            self.live_docs,
            self.garbage_before,
            self.garbage_after,
            self.merkle_root.to_hex()
        )
    }

    /// INV-002: compaction telemetry never makes a reserve disclosure claim.
    #[must_use]
    pub const fn reserve_disclosure_claim(&self) -> bool {
        false
    }

    /// INV-002: compaction telemetry never authorizes operational execution.
    #[must_use]
    pub const fn execution_authorized(&self) -> bool {
        false
    }

    /// INV-002: compaction telemetry never constitutes geotechnical sign-off.
    #[must_use]
    pub const fn geotechnical_signoff(&self) -> bool {
        false
    }

    /// INV-002: compaction telemetry never asserts regulatory compliance.
    #[must_use]
    pub const fn regulatory_compliance_claim(&self) -> bool {
        false
    }
}

#[derive(Debug, Clone)]
struct LoadedRun {
    file_name: String,
    run: PostingRun,
    uniform_doc_len: Option<u16>,
    min_doc_id: u32,
    max_doc_id: u32,
}

impl LoadedRun {
    fn from_run(file_name: String, run: PostingRun) -> Self {
        let uniform_doc_len = run
            .doc_lengths()
            .first()
            .copied()
            .filter(|&first| run.doc_lengths().iter().all(|&l| l == first));
        let min_doc_id = run.doc_ids().first().copied().unwrap_or(u32::MAX);
        let max_doc_id = run.doc_ids().last().copied().unwrap_or(0);
        Self {
            file_name,
            run,
            uniform_doc_len,
            min_doc_id,
            max_doc_id,
        }
    }

    #[inline]
    fn may_contain(&self, doc_id: u32) -> bool {
        !self.run.doc_ids().is_empty() && doc_id >= self.min_doc_id && doc_id <= self.max_doc_id
    }
}

/// On-disk atomic generation manifest (`PMAN` v1 + CRC32C).
///
/// Each entry `(doc_id, cutoff_run_id)` in `superseded_before` marks `doc_id` dead in every
/// immutable run whose `run_id < cutoff_run_id` (`u64::MAX` means deleted across all runs).
#[derive(Debug, Clone, PartialEq, Eq)]
struct WallManifest {
    generation: u64,
    next_run_id: u64,
    wall_tag: String,
    active_run_files: Vec<String>,
    superseded_before: Vec<(u32, u64)>,
}

impl WallManifest {
    fn to_bytes(&self) -> Vec<u8> {
        let mut enc = Encoder::new_frame(MANIFEST_TAG, MANIFEST_VERSION);
        enc.put_u64(self.generation);
        enc.put_u64(self.next_run_id);
        enc.put_str(&self.wall_tag);
        enc.put_u32(self.active_run_files.len() as u32);
        for name in &self.active_run_files {
            enc.put_str(name);
        }
        enc.put_u32(self.superseded_before.len() as u32);
        for &(id, cutoff_run_id) in &self.superseded_before {
            enc.put_u32(id);
            enc.put_u64(cutoff_run_id);
        }
        enc.finish()
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut dec = Decoder::open_frame(bytes, MANIFEST_TAG, MANIFEST_VERSION, MANIFEST_VERSION)
            .map_err(|e| refuse_integrity(format!("wall manifest decode error: {e}")))?;
        let generation = dec
            .get_u64()
            .map_err(|e| refuse_integrity(format!("wall manifest generation: {e}")))?;
        let next_run_id = dec
            .get_u64()
            .map_err(|e| refuse_integrity(format!("wall manifest next_run_id: {e}")))?;
        let wall_tag = dec
            .get_str(256)
            .map_err(|e| refuse_integrity(format!("wall manifest wall_tag: {e}")))?
            .to_string();
        let run_count = dec
            .get_u32()
            .map_err(|e| refuse_integrity(format!("wall manifest run_count: {e}")))?
            as usize;
        if run_count > 100_000 || run_count.saturating_mul(5) > dec.remaining() {
            return Err(refuse_integrity("wall manifest run_count out of bounds"));
        }
        let mut active_run_files = Vec::with_capacity(run_count);
        for _ in 0..run_count {
            let name = dec
                .get_str(256)
                .map_err(|e| refuse_integrity(format!("wall manifest run file: {e}")))?
                .to_string();
            active_run_files.push(name);
        }
        let tomb_count = dec
            .get_u32()
            .map_err(|e| refuse_integrity(format!("wall manifest tomb_count: {e}")))?
            as usize;
        if tomb_count > 20_000_000 || tomb_count.saturating_mul(12) > dec.remaining() {
            return Err(refuse_integrity("wall manifest tomb_count out of bounds"));
        }
        let mut superseded_before = Vec::with_capacity(tomb_count);
        for _ in 0..tomb_count {
            let id = dec
                .get_u32()
                .map_err(|e| refuse_integrity(format!("wall manifest tombstone id: {e}")))?;
            let cutoff = dec
                .get_u64()
                .map_err(|e| refuse_integrity(format!("wall manifest tombstone cutoff: {e}")))?;
            superseded_before.push((id, cutoff));
        }
        dec.finish()
            .map_err(|e| refuse_integrity(format!("wall manifest trailing bytes: {e}")))?;
        Ok(Self {
            generation,
            next_run_id,
            wall_tag,
            active_run_files,
            superseded_before,
        })
    }
}

fn atomic_write_synced(path: &Path, bytes: &[u8]) -> Result<(), Refusal> {
    let parent = path
        .parent()
        .ok_or_else(|| refuse_io(format!("path {} has no parent directory", path.display())))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| refuse_io(format!("invalid filename for {}", path.display())))?;
    let tmp_path = parent.join(format!(".{file_name}.tmp"));
    let mut f = File::create(&tmp_path)
        .map_err(|e| refuse_io(format!("create {}: {e}", tmp_path.display())))?;
    f.write_all(bytes)
        .map_err(|e| refuse_io(format!("write {}: {e}", tmp_path.display())))?;
    f.sync_all()
        .map_err(|e| refuse_io(format!("sync {}: {e}", tmp_path.display())))?;
    drop(f);
    fs::rename(&tmp_path, path).map_err(|e| {
        refuse_io(format!(
            "rename {} -> {}: {e}",
            tmp_path.display(),
            path.display()
        ))
    })?;
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Physically isolated, bounded-RAM log-structured inverted posting index for a single
/// [`Confidentiality`] wall (`INV-007`).
#[derive(Debug)]
pub struct WallPostingIndex {
    wall_dir: PathBuf,
    wall_tag: String,
    flush_threshold_docs: usize,
    generation: u64,
    next_run_id: u64,
    runs: Vec<LoadedRun>,
    /// Run-epoch superseding map: `doc_id -> cutoff_run_id` means `doc_id` is dead in every
    /// immutable run with `run_id < cutoff_run_id` (`u64::MAX` = tombstoned across all runs).
    superseded_before: BTreeMap<u32, u64>,
    /// Active bounded in-memory staging buffer flushed to an immutable `FMT-POSTIDX-1` run when
    /// `staged_docs.len() >= flush_threshold_docs`.
    staged_docs: BTreeMap<u32, u16>,
    staged_terms: BTreeMap<String, Vec<u32>>,
}

impl WallPostingIndex {
    /// Opens or initializes the physically isolated posting index directory for `scope` under
    /// `root_dir`. Each distinct `scope` maps to a distinct `<root_dir>/wall_<blake3>/` directory.
    ///
    /// # Errors
    /// Returns `FMINE-REF-506` on I/O errors or `FMINE-REF-505` if the on-disk manifest or any
    /// `FMT-POSTIDX-1` run fails CRC32C / BLAKE3 Merkle verification.
    pub fn open(
        root_dir: impl AsRef<Path>,
        scope: &Confidentiality,
        flush_threshold_docs: usize,
    ) -> Result<Self, Refusal> {
        let wall_tag = canonical_wall_tag(scope);
        let wall_hash = blake3_hash(wall_tag.as_bytes()).to_hex();
        let wall_dir = root_dir.as_ref().join(format!("wall_{}", &wall_hash[..24]));
        fs::create_dir_all(&wall_dir)
            .map_err(|e| refuse_io(format!("create wall dir {}: {e}", wall_dir.display())))?;
        let threshold = flush_threshold_docs.max(1);
        let manifest_path = wall_dir.join("manifest.pman");

        if manifest_path.exists() {
            let bytes = fs::read(&manifest_path)
                .map_err(|e| refuse_io(format!("read {}: {e}", manifest_path.display())))?;
            let manifest = WallManifest::from_bytes(&bytes)?;
            if manifest.wall_tag != wall_tag {
                return Err(refuse_integrity(format!(
                    "wall manifest tag '{}' does not match requested wall '{wall_tag}'",
                    manifest.wall_tag
                )));
            }
            let mut runs = Vec::with_capacity(manifest.active_run_files.len());
            for file_name in &manifest.active_run_files {
                let run_path = wall_dir.join(file_name);
                let run_bytes = fs::read(&run_path)
                    .map_err(|e| refuse_io(format!("read run {}: {e}", run_path.display())))?;
                let run = PostingRun::from_bytes(&run_bytes)
                    .map_err(|e| refuse_integrity(format!("decode run {file_name}: {e}")))?;
                if run.wall_tag() != wall_tag {
                    return Err(refuse_integrity(format!(
                        "run {file_name} wall_tag '{}' mismatches '{wall_tag}'",
                        run.wall_tag()
                    )));
                }
                runs.push(LoadedRun::from_run(file_name.clone(), run));
            }
            let superseded_before: BTreeMap<u32, u64> =
                manifest.superseded_before.into_iter().collect();
            Ok(Self {
                wall_dir,
                wall_tag,
                flush_threshold_docs: threshold,
                generation: manifest.generation,
                next_run_id: manifest.next_run_id,
                runs,
                superseded_before,
                staged_docs: BTreeMap::new(),
                staged_terms: BTreeMap::new(),
            })
        } else {
            let index = Self {
                wall_dir,
                wall_tag,
                flush_threshold_docs: threshold,
                generation: 1,
                next_run_id: 1,
                runs: Vec::new(),
                superseded_before: BTreeMap::new(),
                staged_docs: BTreeMap::new(),
                staged_terms: BTreeMap::new(),
            };
            index.persist_manifest()?;
            Ok(index)
        }
    }

    /// Physical directory dedicated exclusively to this confidentiality wall.
    #[must_use]
    pub fn wall_dir(&self) -> &Path {
        &self.wall_dir
    }

    /// Canonical wall tag for this index.
    #[must_use]
    pub fn wall_tag(&self) -> &str {
        &self.wall_tag
    }

    /// Current manifest generation counter.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Number of active immutable `FMT-POSTIDX-1` runs on disk.
    #[must_use]
    pub fn active_run_count(&self) -> usize {
        self.runs.len()
    }

    #[inline]
    fn is_dead_in_run(&self, doc_id: u32, run_id: u64) -> bool {
        self.superseded_before
            .get(&doc_id)
            .is_some_and(|&cutoff| run_id < cutoff)
    }

    #[inline]
    fn run_has_dead(&self, run_id: u64) -> bool {
        self.superseded_before
            .values()
            .any(|&cutoff| run_id < cutoff)
    }

    fn doc_exists_in_flushed_runs(&self, doc_id: u32) -> bool {
        self.runs
            .iter()
            .rev()
            .any(|lr| lr.may_contain(doc_id) && lr.run.doc_length(doc_id).is_some())
    }

    /// Number of dead/superseded document versions stored inside immutable runs awaiting compaction.
    #[must_use]
    pub fn garbage_docs(&self) -> u64 {
        if self.superseded_before.is_empty() || self.runs.is_empty() {
            return 0;
        }
        let mut dead = 0u64;
        for lr in &self.runs {
            let rid = lr.run.run_id();
            for (&doc_id, &cutoff) in &self.superseded_before {
                if rid < cutoff && lr.may_contain(doc_id) && lr.run.doc_length(doc_id).is_some() {
                    dead += 1;
                }
            }
        }
        dead
    }

    /// Total live document count across immutable runs plus staged buffer (excluding superseded/deleted versions).
    #[must_use]
    pub fn live_docs(&self) -> u64 {
        let total: u64 = self
            .runs
            .iter()
            .map(|r| r.run.doc_count() as u64)
            .sum::<u64>()
            + self.staged_docs.len() as u64;
        total.saturating_sub(self.garbage_docs())
    }

    /// Ratio `garbage / (live + garbage)` in `[0.0, 1.0]`.
    #[must_use]
    pub fn index_garbage_ratio(&self) -> f64 {
        let live = self.live_docs();
        let garb = self.garbage_docs();
        let denom = live + garb;
        if denom == 0 {
            0.0
        } else {
            garb as f64 / denom as f64
        }
    }

    /// Deterministic BLAKE3 Merkle root committing to all flushed runs and superseding tombstones in this wall.
    #[must_use]
    pub fn wall_merkle_root(&self) -> Digest32 {
        let mut enc = Encoder::default();
        enc.put_fixed(b"FMNE-WALL-POSTIDX-ROOT-V1");
        enc.put_str(&self.wall_tag);
        enc.put_u32(self.runs.len() as u32);
        for lr in &self.runs {
            enc.put_fixed(&lr.run.merkle_root().0);
        }
        enc.put_u32(self.superseded_before.len() as u32);
        for (&t, &cutoff) in &self.superseded_before {
            enc.put_u32(t);
            enc.put_u64(cutoff);
        }
        blake3_hash(&enc.finish())
    }

    fn scrub_staged_doc(&mut self, doc_id: u32) {
        if self.staged_docs.remove(&doc_id).is_some() {
            self.staged_terms.retain(|_, ids| {
                ids.retain(|&id| id != doc_id);
                !ids.is_empty()
            });
        }
    }

    /// Ingests one document `(doc_id, body)` into this wall's bounded staging buffer, flushing
    /// automatically to an immutable `FMT-POSTIDX-1` run when the buffer reaches `flush_threshold_docs`.
    ///
    /// If `doc_id` already exists in staging or in an older immutable run, the older version is
    /// superseded cleanly without resurrecting stale terms or double-counting `live_docs`.
    ///
    /// # Errors
    /// Returns `FMINE-REF-506` / `FMINE-REF-505` if an automatic run flush fails.
    pub fn ingest_doc(&mut self, doc_id: u32, body: &str) -> Result<(), Refusal> {
        if self.staged_docs.contains_key(&doc_id) {
            self.scrub_staged_doc(doc_id);
        }
        if self.doc_exists_in_flushed_runs(doc_id) {
            // Supersede every already-flushed run (`run_id < self.next_run_id`) while leaving
            // the newly staged version (and its upcoming run `>= self.next_run_id`) live!
            self.superseded_before.insert(doc_id, self.next_run_id);
        } else {
            self.superseded_before.remove(&doc_id);
        }
        // Fast ASCII lowercase path avoids per-document `String` heap allocations when terms are
        // already present in `staged_terms` (critical for 10^6+ low-vocabulary streaming ingest).
        let is_lower_ascii = body.bytes().all(|b| !b.is_ascii_uppercase());
        let mut token_count = 0usize;
        if is_lower_ascii {
            let bytes = body.as_bytes();
            let mut i = 0usize;
            while i < bytes.len() {
                while i < bytes.len() && !(bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let start = i;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                let len = i - start;
                if len > 0 && len <= fmine_array::postidx::MAX_TERM_BYTES {
                    token_count += 1;
                    let tok = &body[start..i];
                    if let Some(list) = self.staged_terms.get_mut(tok) {
                        if list.last().copied() != Some(doc_id) {
                            list.push(doc_id);
                        }
                    } else {
                        self.staged_terms.insert(tok.to_string(), vec![doc_id]);
                    }
                }
            }
        } else {
            let tokens = tokenize_ascii(body);
            token_count = tokens.len();
            for tok in tokens {
                if let Some(list) = self.staged_terms.get_mut(&tok) {
                    if list.last().copied() != Some(doc_id) {
                        list.push(doc_id);
                    }
                } else {
                    self.staged_terms.insert(tok, vec![doc_id]);
                }
            }
        }
        let doc_len = token_count.min(usize::from(u16::MAX)) as u16;
        self.staged_docs.insert(doc_id, doc_len);
        if self.staged_docs.len() >= self.flush_threshold_docs {
            self.flush()?;
        }
        Ok(())
    }

    /// Marks `doc_id` as superseded/deleted in this wall without rewriting immutable runs until
    /// [`Self::compact`] runs. A staged-only or absent `doc_id` is removed from staging without
    /// inserting phantom garbage tombstones.
    pub fn tombstone(&mut self, doc_id: u32) {
        self.scrub_staged_doc(doc_id);
        if self.doc_exists_in_flushed_runs(doc_id) {
            self.superseded_before.insert(doc_id, u64::MAX);
        }
    }

    /// Flushes any staged documents into a new immutable `FMT-POSTIDX-1` run on disk and updates
    /// the wall manifest atomically.
    ///
    /// # Errors
    /// Returns `FMINE-REF-506` on I/O failure or `FMINE-REF-505` on run encoding failure.
    pub fn flush(&mut self) -> Result<(), Refusal> {
        if self.staged_docs.is_empty() {
            self.persist_manifest()?;
            return Ok(());
        }
        let doc_ids: Vec<u32> = self.staged_docs.keys().copied().collect();
        let doc_lengths: Vec<u16> = self.staged_docs.values().copied().collect();
        let mut entries = Vec::with_capacity(self.staged_terms.len());
        for (term, mut ids) in std::mem::take(&mut self.staged_terms) {
            ids.retain(|id| self.staged_docs.contains_key(id));
            if ids.is_empty() {
                continue;
            }
            ids.sort_unstable();
            ids.dedup();
            let postings = PostingList::from_sorted_unique(&ids)
                .map_err(|e| refuse_integrity(format!("encode postings for '{term}': {e}")))?;
            entries.push(TermPosting { term, postings });
        }
        self.staged_docs.clear();

        let run_id = self.next_run_id;
        self.next_run_id += 1;
        let run = PostingRun::new(run_id, self.wall_tag.clone(), doc_ids, doc_lengths, entries)
            .map_err(|e| refuse_integrity(format!("construct FMT-POSTIDX-1 run {run_id}: {e}")))?;
        let file_name = format!("run_{:06}_{:06}.pidx", self.generation, run_id);
        let run_path = self.wall_dir.join(&file_name);
        atomic_write_synced(&run_path, &run.to_bytes())?;
        self.runs.push(LoadedRun::from_run(file_name, run));
        self.persist_manifest()?;
        Ok(())
    }

    /// Generational shadow-swap compaction: merges all active immutable runs minus tombstones into
    /// one clean `FMT-POSTIDX-1` generation file, verifies live doc parity, `sync_all`s, and
    /// atomically swaps the manifest so `garbage_docs == 0`.
    ///
    /// # Errors
    /// Returns `FMINE-REF-506` on I/O failure or `FMINE-REF-505` on parity/integrity mismatch.
    pub fn compact(&mut self) -> Result<WallCompactionReport, Refusal> {
        if !self.staged_docs.is_empty() {
            self.flush()?;
        }
        let runs_merged = self.runs.len();
        let garbage_before = self.garbage_docs();
        let ratio_before = self.index_garbage_ratio();

        let mut merged_docs: BTreeMap<u32, u16> = BTreeMap::new();
        let mut merged_terms: BTreeMap<String, Vec<u32>> = BTreeMap::new();
        for lr in &self.runs {
            let rid = lr.run.run_id();
            for (&doc_id, &len) in lr.run.doc_ids().iter().zip(lr.run.doc_lengths()) {
                if !self.is_dead_in_run(doc_id, rid) {
                    merged_docs.insert(doc_id, len);
                }
            }
            for entry in lr.run.entries() {
                let dst = merged_terms.entry(entry.term.clone()).or_default();
                for doc_id in entry.postings.to_vec() {
                    if !self.is_dead_in_run(doc_id, rid) {
                        dst.push(doc_id);
                    }
                }
            }
        }

        let doc_ids: Vec<u32> = merged_docs.keys().copied().collect();
        let doc_lengths: Vec<u16> = merged_docs.values().copied().collect();
        let mut entries = Vec::with_capacity(merged_terms.len());
        for (term, mut ids) in merged_terms {
            ids.sort_unstable();
            ids.dedup();
            if ids.is_empty() {
                continue;
            }
            let postings = PostingList::from_sorted_unique(&ids)
                .map_err(|e| refuse_integrity(format!("compact postings '{term}': {e}")))?;
            entries.push(TermPosting { term, postings });
        }

        let new_gen = self.generation + 1;
        let new_run_id = self.next_run_id;
        self.next_run_id += 1;

        let new_runs = if doc_ids.is_empty() {
            Vec::new()
        } else {
            let compacted = PostingRun::new(
                new_run_id,
                self.wall_tag.clone(),
                doc_ids,
                doc_lengths,
                entries,
            )
            .map_err(|e| refuse_integrity(format!("compact run build: {e}")))?;
            let bytes = compacted.to_bytes();
            // Verify round-trip integrity before swapping manifest.
            let verified = PostingRun::from_bytes(&bytes)
                .map_err(|e| refuse_integrity(format!("compact run verify: {e}")))?;
            if verified.merkle_root() != compacted.merkle_root()
                || verified.doc_count() != merged_docs.len()
            {
                return Err(refuse_integrity("compacted run parity verification failed"));
            }
            let file_name = format!("run_{:06}_{:06}.pidx", new_gen, new_run_id);
            let run_path = self.wall_dir.join(&file_name);
            atomic_write_synced(&run_path, &bytes)?;
            vec![LoadedRun::from_run(file_name, compacted)]
        };

        self.generation = new_gen;
        self.runs = new_runs;
        self.superseded_before.clear();
        self.persist_manifest()?;

        let live_docs = self.live_docs();
        let merkle_root = self.wall_merkle_root();
        Ok(WallCompactionReport {
            wall_tag: self.wall_tag.clone(),
            generation: self.generation,
            runs_merged,
            live_docs,
            garbage_before,
            garbage_after: 0,
            index_garbage_ratio_before: ratio_before,
            index_garbage_ratio_after: 0.0,
            merkle_root,
        })
    }

    fn persist_manifest(&self) -> Result<(), Refusal> {
        let manifest = WallManifest {
            generation: self.generation,
            next_run_id: self.next_run_id,
            wall_tag: self.wall_tag.clone(),
            active_run_files: self.runs.iter().map(|r| r.file_name.clone()).collect(),
            superseded_before: self
                .superseded_before
                .iter()
                .map(|(&id, &cutoff)| (id, cutoff))
                .collect(),
        };
        let manifest_path = self.wall_dir.join("manifest.pman");
        atomic_write_synced(&manifest_path, &manifest.to_bytes())
    }

    /// Exact live document count containing `term` in this wall alone.
    #[must_use]
    pub fn count_term(&self, raw_term: &str) -> u64 {
        let tokens = tokenize_ascii(raw_term);
        let Some(term) = tokens.first() else {
            return 0;
        };
        self.term_doc_freq(term)
    }

    fn term_doc_freq(&self, term: &str) -> u64 {
        let mut df = 0u64;
        for lr in &self.runs {
            let rid = lr.run.run_id();
            if let Some(pl) = lr.run.find_term(term) {
                let mut count = pl.len() as u64;
                if !self.superseded_before.is_empty() {
                    for (&doc_id, &cutoff) in &self.superseded_before {
                        if rid < cutoff && lr.may_contain(doc_id) && pl.contains(doc_id) {
                            count = count.saturating_sub(1);
                        }
                    }
                }
                df += count;
            }
        }
        if let Some(ids) = self.staged_terms.get(term) {
            for &id in ids {
                if self.staged_docs.contains_key(&id) {
                    df += 1;
                }
            }
        }
        df
    }

    fn wall_avg_doc_len(&self) -> f64 {
        let live = self.live_docs();
        if live == 0 {
            return 1.0;
        }
        let mut tokens: u64 = self.runs.iter().map(|r| r.run.total_tokens()).sum();
        tokens += self
            .staged_docs
            .values()
            .map(|&l| u64::from(l))
            .sum::<u64>();
        if !self.superseded_before.is_empty() {
            for lr in &self.runs {
                let rid = lr.run.run_id();
                for (&doc_id, &cutoff) in &self.superseded_before {
                    if rid < cutoff
                        && lr.may_contain(doc_id)
                        && let Some(l) = lr.run.doc_length(doc_id)
                    {
                        tokens = tokens.saturating_sub(u64::from(l));
                    }
                }
            }
        }
        (tokens as f64 / live as f64).max(1.0)
    }

    /// Exact conjunctive (AND) search over this wall's isolated posting runs with deterministic
    /// wall-local BM25 scoring (`fmine_core::det::ln`, `BitwisePortable`).
    #[must_use]
    pub fn search_and(&self, query: &str, limit: usize) -> PostingSearchResponse {
        let mut q_terms = tokenize_ascii(query);
        q_terms.sort();
        q_terms.dedup();

        let live_docs = self.live_docs();
        let garbage_docs = self.garbage_docs();
        let wall_merkle_root = self.wall_merkle_root();

        if q_terms.is_empty() || live_docs == 0 {
            return PostingSearchResponse {
                wall_tag: self.wall_tag.clone(),
                hits: Vec::new(),
                total_hits: 0,
                live_docs,
                garbage_docs,
                wall_merkle_root,
            };
        }

        let n_f = live_docs as f64;
        let avgdl = self.wall_avg_doc_len();
        let mut idf_sum = 0.0f64;
        for term in &q_terms {
            let df = self.term_doc_freq(term) as f64;
            if df <= 0.0 {
                return PostingSearchResponse {
                    wall_tag: self.wall_tag.clone(),
                    hits: Vec::new(),
                    total_hits: 0,
                    live_docs,
                    garbage_docs,
                    wall_merkle_root,
                };
            }
            let idf = ln(((n_f - df + 0.5) / (df + 0.5)) + 1.0);
            idf_sum += idf.max(0.0);
        }

        let bm25_for_len = |dl: u16| -> f64 {
            let tf = 1.0;
            let norm = 1.0 - BM25_B + BM25_B * (f64::from(dl) / avgdl);
            idf_sum * ((tf * (BM25_K1 + 1.0)) / (tf + BM25_K1 * norm))
        };

        let mut total_hits = 0u64;
        let mut scored: Vec<PostingHit> = Vec::new();

        for lr in &self.runs {
            let rid = lr.run.run_id();
            let run_clean = !self.run_has_dead(rid);
            let mut term_lists: Vec<&PostingList> = Vec::with_capacity(q_terms.len());
            let mut missing = false;
            for t in &q_terms {
                match lr.run.find_term(t) {
                    Some(pl) => term_lists.push(pl),
                    None => {
                        missing = true;
                        break;
                    }
                }
            }
            if missing {
                continue;
            }
            term_lists.sort_by_key(|pl| pl.len());

            // Fast exact path when a run has uniform document length and all query terms cover the
            // entire run (the 10^6 low-vocab repeated-lithology regime!): every doc has the exact
            // same BM25 score and ties break by ascending `doc_id`.
            if let Some(u_len) = lr.uniform_doc_len
                && run_clean
                && term_lists.iter().all(|pl| pl.len() == lr.run.doc_count())
            {
                total_hits += lr.run.doc_count() as u64;
                let score = bm25_for_len(u_len);
                for &doc_id in lr.run.doc_ids().iter().take(limit) {
                    scored.push(PostingHit { doc_id, score });
                }
                continue;
            }

            let mut matched = if term_lists.len() == 1 {
                term_lists[0].to_vec()
            } else {
                let mut cur = term_lists[0].intersect(term_lists[1]);
                for pl in &term_lists[2..] {
                    cur.retain(|&id| pl.contains(id));
                }
                cur
            };
            if !run_clean {
                matched.retain(|&id| !self.is_dead_in_run(id, rid));
            }
            total_hits += matched.len() as u64;
            if let Some(u_len) = lr.uniform_doc_len {
                let score = bm25_for_len(u_len);
                for doc_id in matched.into_iter().take(limit) {
                    scored.push(PostingHit { doc_id, score });
                }
            } else {
                for doc_id in matched {
                    let dl = lr.run.doc_length(doc_id).unwrap_or(1);
                    scored.push(PostingHit {
                        doc_id,
                        score: bm25_for_len(dl),
                    });
                }
            }
        }

        // Also include any unflushed staged documents.
        if !self.staged_docs.is_empty() {
            let mut staged_sets: Vec<&[u32]> = Vec::with_capacity(q_terms.len());
            let mut all_present = true;
            for t in &q_terms {
                match self.staged_terms.get(t) {
                    Some(v) => staged_sets.push(v.as_slice()),
                    None => {
                        all_present = false;
                        break;
                    }
                }
            }
            if all_present && !staged_sets.is_empty() {
                let mut cur: Vec<u32> = staged_sets[0]
                    .iter()
                    .copied()
                    .filter(|id| self.staged_docs.contains_key(id))
                    .collect();
                cur.sort_unstable();
                cur.dedup();
                for other in &staged_sets[1..] {
                    let other_set: BTreeSet<u32> = other.iter().copied().collect();
                    cur.retain(|id| other_set.contains(id));
                }
                total_hits += cur.len() as u64;
                for doc_id in cur {
                    let dl = self.staged_docs.get(&doc_id).copied().unwrap_or(1);
                    scored.push(PostingHit {
                        doc_id,
                        score: bm25_for_len(dl),
                    });
                }
            }
        }

        scored.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then_with(|| a.doc_id.cmp(&b.doc_id))
        });
        scored.truncate(limit);

        PostingSearchResponse {
            wall_tag: self.wall_tag.clone(),
            hits: scored,
            total_hits,
            live_docs,
            garbage_docs,
            wall_merkle_root,
        }
    }
}
