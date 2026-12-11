//! `FMT-POSTIDX-1` immutable wall-isolated inverted posting-index run codec (`NB-20.3`, plan §28.5 `L-2`).
//! Determinism: BitwisePortable (pure integer/bitvector arithmetic, canonical `FMNE` + `PIDX` v1
//! framing, Castagnoli CRC32C, and BLAKE3 Merkle root; zero floating-point arithmetic, zero `unsafe`).
//!
//! Encodes strictly ascending `u32` document ID posting lists using two adaptive lossless codecs:
//! - [`RoaringBitmap`]: 16-bit high-key chunks selecting the smallest canonical container among
//!   sorted `Array(Vec<u16>)`, maximal `Run(Vec<(u16, u16)>)`, and 8 KiB `Bitset([u64; 1024])`.
//! - [`EliasFanoList`]: monotone Elias–Fano quasi-succinct coding (`low_bits = floor(log2(u / n))`,
//!   packed lower bits, unary upper bitvector, and deterministic `select1` skip samples every 256
//!   set bits).
//!
//! Both representations decode canonically (`from_bytes(run.to_bytes()) == Ok(run)` and
//! `decoded.to_bytes() == bytes`), enforce strict `Decoder::remaining()` pre-allocation OOM guards,
//! and verify both CRC32C and the BLAKE3 Merkle root over all run metadata and term postings.

use fmine_core::codec::{CodecError, Decoder, Encoder};
use fmine_core::hash::{Digest32, blake3_hash};

use crate::ArrayError;

/// Canonical `FMNE` frame tag for `FMT-POSTIDX-1` (`FMNE` + `PIDX`).
pub const TAG_POSTIDX: [u8; 4] = *b"PIDX";

/// Schema version 1 for `FMT-POSTIDX-1`.
pub const FMT_POSTIDX_V1: u16 = 1;

/// Maximum documents stored in one immutable posting run.
pub const MAX_DOCS_PER_RUN: usize = 20_000_000;

/// Maximum distinct terms stored in one immutable posting run.
pub const MAX_TERMS_PER_RUN: usize = 2_000_000;

/// Maximum UTF-8 byte length of a wall tag or normalized index term.
pub const MAX_TERM_BYTES: usize = 256;

/// Sampling stride for [`EliasFanoList`] `select1` skip acceleration.
const SELECT_SAMPLE_STRIDE: usize = 256;

/// Threshold above which a dense non-run 16-bit chunk switches from `Array` to `Bitset`.
const ROARING_ARRAY_MAX: usize = 4096;

/// Number of `u64` words in a 65,536-bit Roaring bitset container.
const ROARING_BITSET_WORDS: usize = 1024;

const ENC_ROARING: u8 = 0;
const ENC_ELIAS_FANO: u8 = 1;

const CONTAINER_ARRAY: u8 = 0;
const CONTAINER_RUN: u8 = 1;
const CONTAINER_BITSET: u8 = 2;

fn invalid(detail: impl Into<String>) -> ArrayError {
    ArrayError::InvalidPostingRun {
        detail: detail.into(),
    }
}

fn check_alloc_budget(
    dec: &Decoder<'_>,
    count: usize,
    max_count: usize,
    min_bytes_per_elem: usize,
) -> Result<(), ArrayError> {
    if count > max_count {
        return Err(ArrayError::Codec(CodecError::LengthOutOfBounds {
            len: count,
            max: max_count,
        }));
    }
    let needed = count.saturating_mul(min_bytes_per_elem);
    if needed > dec.remaining() {
        return Err(ArrayError::Codec(CodecError::UnexpectedEof {
            needed,
            remaining: dec.remaining(),
        }));
    }
    Ok(())
}

/// Canonical `low_bits = floor(log2(universe / n))` clamped to `0..=31`.
#[must_use]
fn compute_elias_fano_low_bits(max_id: u32, len: usize) -> u8 {
    if len == 0 {
        return 0;
    }
    let universe = u64::from(max_id) + 1;
    let avg_gap = universe / (len as u64);
    if avg_gap <= 1 {
        0
    } else {
        let bits = 63 - avg_gap.leading_zeros();
        bits.min(31) as u8
    }
}

/// Quasi-succinct Elias–Fano monotone `u32` posting sequence with `select1` skip acceleration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EliasFanoList {
    len: u32,
    low_bits: u8,
    lower_words: Vec<u64>,
    upper_words: Vec<u64>,
    /// Bit position of every `SELECT_SAMPLE_STRIDE`-th set bit in `upper_words` (derived, not serialized).
    select_samples: Vec<u32>,
}

impl EliasFanoList {
    /// Builds an [`EliasFanoList`] from strictly ascending `u32` document IDs.
    ///
    /// # Errors
    /// Returns [`ArrayError::InvalidPostingRun`] when `ids` is empty, exceeds [`MAX_DOCS_PER_RUN`],
    /// or is not strictly increasing.
    pub fn from_sorted_unique(ids: &[u32]) -> Result<Self, ArrayError> {
        if ids.is_empty() {
            return Err(invalid("Elias-Fano posting list must be non-empty"));
        }
        if ids.len() > MAX_DOCS_PER_RUN {
            return Err(ArrayError::Codec(CodecError::LengthOutOfBounds {
                len: ids.len(),
                max: MAX_DOCS_PER_RUN,
            }));
        }
        let mut prev = ids[0];
        for &id in &ids[1..] {
            if id <= prev {
                return Err(invalid(format!(
                    "posting IDs not strictly ascending: {id} after {prev}"
                )));
            }
            prev = id;
        }
        let max_id = ids[ids.len() - 1];
        let low_bits = compute_elias_fano_low_bits(max_id, ids.len());
        let total_lower_bits = ids.len().saturating_mul(usize::from(low_bits));
        let lower_word_count = total_lower_bits.div_ceil(64);
        let mut lower_words = vec![0u64; lower_word_count];

        let max_upper = (max_id >> low_bits) as usize;
        let max_bit_pos = max_upper
            .checked_add(ids.len() - 1)
            .ok_or_else(|| invalid("Elias-Fano upper bitvector length overflowed"))?;
        let upper_word_count = (max_bit_pos / 64) + 1;
        let mut upper_words = vec![0u64; upper_word_count];

        let low_mask = if low_bits == 0 {
            0u64
        } else {
            (1u64 << low_bits) - 1
        };

        for (idx, &id) in ids.iter().enumerate() {
            if low_bits > 0 {
                let low_val = u64::from(id) & low_mask;
                let bit_offset = idx * usize::from(low_bits);
                let word_idx = bit_offset / 64;
                let bit_in_word = bit_offset % 64;
                lower_words[word_idx] |= low_val << bit_in_word;
                if bit_in_word + usize::from(low_bits) > 64 {
                    lower_words[word_idx + 1] |= low_val >> (64 - bit_in_word);
                }
            }
            let hi = (id >> low_bits) as usize;
            let pos = hi + idx;
            upper_words[pos / 64] |= 1u64 << (pos % 64);
        }

        let select_samples = build_select_samples(&upper_words);
        Ok(Self {
            len: ids.len() as u32,
            low_bits,
            lower_words,
            upper_words,
            select_samples,
        })
    }

    /// Number of document IDs in this list.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len as usize
    }

    /// Always `false` for valid lists.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Encoded payload byte footprint (excluding outer frame headers).
    #[must_use]
    pub fn encoded_bytes(&self) -> usize {
        1 + 4 + 1 + 4 + self.lower_words.len() * 8 + 4 + self.upper_words.len() * 8
    }

    /// Reads the `idx`-th document ID (`0 <= idx < len`) using `select_samples` acceleration.
    #[must_use]
    pub fn get(&self, idx: usize) -> Option<u32> {
        if idx >= self.len as usize {
            return None;
        }
        let sample_idx = idx / SELECT_SAMPLE_STRIDE;
        let mut remaining = idx % SELECT_SAMPLE_STRIDE;
        let start_bit = usize::try_from(*self.select_samples.get(sample_idx)?).ok()?;
        let mut word_idx = start_bit / 64;
        let bit_in_word = start_bit % 64;
        let mut word = self.upper_words.get(word_idx).copied()? & (!0u64 << bit_in_word);
        let bit_pos = loop {
            let ones = word.count_ones() as usize;
            if remaining < ones {
                // Clear `remaining` lowest set bits.
                for _ in 0..remaining {
                    word &= word - 1;
                }
                break word_idx * 64 + (word.trailing_zeros() as usize);
            }
            remaining -= ones;
            word_idx += 1;
            word = *self.upper_words.get(word_idx)?;
        };
        let hi = (bit_pos - idx) as u32;
        let low = self.read_low(idx);
        Some((hi << self.low_bits) | low)
    }

    /// Binary searches the Elias–Fano list for `target`.
    #[must_use]
    pub fn contains(&self, target: u32) -> bool {
        let mut lo = 0usize;
        let mut hi = self.len as usize;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let Some(val) = self.get(mid) else {
                return false;
            };
            match val.cmp(&target) {
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
                std::cmp::Ordering::Equal => return true,
            }
        }
        false
    }

    /// Decodes all document IDs in strictly ascending order.
    #[must_use]
    pub fn to_vec(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity(self.len as usize);
        let mut idx = 0usize;
        for (w_idx, &mut_w) in self.upper_words.iter().enumerate() {
            let mut w = mut_w;
            let base = w_idx * 64;
            while w != 0 {
                let tz = w.trailing_zeros() as usize;
                let bit_pos = base + tz;
                let hi = (bit_pos - idx) as u32;
                let low = self.read_low(idx);
                out.push((hi << self.low_bits) | low);
                idx += 1;
                w &= w - 1;
            }
        }
        out
    }

    fn read_low(&self, idx: usize) -> u32 {
        if self.low_bits == 0 {
            return 0;
        }
        let lb = usize::from(self.low_bits);
        let bit_offset = idx * lb;
        let word_idx = bit_offset / 64;
        let bit_in_word = bit_offset % 64;
        let mask = (1u64 << lb) - 1;
        let mut v = (self.lower_words[word_idx] >> bit_in_word) & mask;
        if bit_in_word + lb > 64 {
            let spill = bit_in_word + lb - 64;
            let high_part = self.lower_words[word_idx + 1] & ((1u64 << spill) - 1);
            v |= high_part << (lb - spill);
        }
        v as u32
    }

    fn encode_into(&self, enc: &mut Encoder) {
        enc.put_u32(self.len);
        enc.put_u8(self.low_bits);
        enc.put_u32(self.lower_words.len() as u32);
        for &w in &self.lower_words {
            enc.put_u64(w);
        }
        enc.put_u32(self.upper_words.len() as u32);
        for &w in &self.upper_words {
            enc.put_u64(w);
        }
    }

    fn decode_from(dec: &mut Decoder<'_>) -> Result<Self, ArrayError> {
        let len = dec.get_u32()? as usize;
        if len == 0 {
            return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
        }
        if len > MAX_DOCS_PER_RUN {
            return Err(ArrayError::Codec(CodecError::LengthOutOfBounds {
                len,
                max: MAX_DOCS_PER_RUN,
            }));
        }
        let low_bits = dec.get_u8()?;
        if low_bits > 31 {
            return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
        }
        let expected_lower_words = len.saturating_mul(usize::from(low_bits)).div_ceil(64);
        let lower_len = dec.get_u32()? as usize;
        if lower_len != expected_lower_words {
            return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
        }
        check_alloc_budget(dec, lower_len, MAX_DOCS_PER_RUN, 8)?;
        let mut lower_words = Vec::with_capacity(lower_len);
        for _ in 0..lower_len {
            lower_words.push(dec.get_u64()?);
        }
        // Reject non-zero padding bits in final lower word for strict canonicality.
        let used_tail_bits = (len.saturating_mul(usize::from(low_bits))) % 64;
        if used_tail_bits != 0
            && let Some(&last) = lower_words.last()
            && (last >> used_tail_bits) != 0
        {
            return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
        }

        let upper_len = dec.get_u32()? as usize;
        if upper_len == 0 {
            return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
        }
        check_alloc_budget(dec, upper_len, MAX_DOCS_PER_RUN, 8)?;
        let mut upper_words = Vec::with_capacity(upper_len);
        let mut ones_total = 0usize;
        for _ in 0..upper_len {
            let w = dec.get_u64()?;
            ones_total = ones_total.saturating_add(w.count_ones() as usize);
            upper_words.push(w);
        }
        if ones_total != len || upper_words.last().copied().unwrap_or(0) == 0 {
            return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
        }

        let select_samples = build_select_samples(&upper_words);
        let list = Self {
            len: len as u32,
            low_bits,
            lower_words,
            upper_words,
            select_samples,
        };
        // Verify strict ascending order and canonical `low_bits` choice.
        let mut prev: Option<u32> = None;
        let mut idx = 0usize;
        let mut max_id = 0u32;
        for (w_idx, &mut_w) in list.upper_words.iter().enumerate() {
            let mut w = mut_w;
            let base = w_idx * 64;
            while w != 0 {
                let tz = w.trailing_zeros() as usize;
                let bit_pos = base + tz;
                let hi_usize = bit_pos - idx;
                let hi = u32::try_from(hi_usize)
                    .map_err(|_| ArrayError::Codec(CodecError::NonCanonicalOrder))?;
                let shifted = hi
                    .checked_shl(u32::from(low_bits))
                    .ok_or(ArrayError::Codec(CodecError::NonCanonicalOrder))?;
                if (shifted >> low_bits) != hi {
                    return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
                }
                let id = shifted | list.read_low(idx);
                if let Some(p) = prev
                    && id <= p
                {
                    return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
                }
                prev = Some(id);
                max_id = id;
                idx += 1;
                w &= w - 1;
            }
        }
        if compute_elias_fano_low_bits(max_id, len) != low_bits {
            return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
        }
        Ok(list)
    }
}

fn build_select_samples(upper_words: &[u64]) -> Vec<u32> {
    let mut samples = Vec::new();
    let mut seen = 0usize;
    let mut next_sample = 0usize;
    for (w_idx, &word_val) in upper_words.iter().enumerate() {
        let mut w = word_val;
        let ones = w.count_ones() as usize;
        if seen + ones <= next_sample {
            seen += ones;
            continue;
        }
        let base = w_idx * 64;
        while w != 0 {
            let tz = w.trailing_zeros() as usize;
            if seen == next_sample {
                samples.push((base + tz) as u32);
                next_sample += SELECT_SAMPLE_STRIDE;
            }
            seen += 1;
            w &= w - 1;
        }
    }
    samples
}

/// 16-bit container inside a [`RoaringBitmap`] chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoaringContainer {
    /// Sorted unique 16-bit low values (`1..=4096` entries).
    Array(Vec<u16>),
    /// Maximal sorted non-overlapping, non-adjacent `(start, len_minus_1)` runs.
    Run(Vec<(u16, u16)>),
    /// Fixed 65,536-bit dense bitmap (`popcount > 4096`).
    Bitset(Box<[u64; ROARING_BITSET_WORDS]>),
}

impl RoaringContainer {
    /// Builds the most compact canonical container for sorted unique `lows`.
    fn from_sorted_lows(lows: &[u16]) -> Self {
        let mut runs: Vec<(u16, u16)> = Vec::new();
        let mut run_start = lows[0];
        let mut run_end = lows[0];
        for &v in &lows[1..] {
            if u32::from(v) == u32::from(run_end) + 1 {
                run_end = v;
            } else {
                runs.push((run_start, run_end - run_start));
                run_start = v;
                run_end = v;
            }
        }
        runs.push((run_start, run_end - run_start));

        let run_bytes = 1 + 4 + runs.len() * 4;
        let array_bytes = if lows.len() <= ROARING_ARRAY_MAX {
            1 + 4 + lows.len() * 2
        } else {
            usize::MAX
        };
        let bitset_bytes = 1 + ROARING_BITSET_WORDS * 8;

        if run_bytes < array_bytes && run_bytes < bitset_bytes {
            Self::Run(runs)
        } else if lows.len() <= ROARING_ARRAY_MAX {
            Self::Array(lows.to_vec())
        } else {
            let mut bits = Box::new([0u64; ROARING_BITSET_WORDS]);
            for &v in lows {
                let idx = usize::from(v);
                bits[idx / 64] |= 1u64 << (idx % 64);
            }
            Self::Bitset(bits)
        }
    }

    #[must_use]
    fn len(&self) -> usize {
        match self {
            Self::Array(a) => a.len(),
            Self::Run(runs) => runs.iter().map(|&(_, d)| usize::from(d) + 1).sum(),
            Self::Bitset(bits) => bits.iter().map(|w| w.count_ones() as usize).sum(),
        }
    }

    #[must_use]
    fn encoded_bytes(&self) -> usize {
        match self {
            Self::Array(a) => 1 + 4 + a.len() * 2,
            Self::Run(r) => 1 + 4 + r.len() * 4,
            Self::Bitset(_) => 1 + ROARING_BITSET_WORDS * 8,
        }
    }

    #[must_use]
    fn contains(&self, low: u16) -> bool {
        match self {
            Self::Array(a) => a.binary_search(&low).is_ok(),
            Self::Run(runs) => {
                let idx = runs.partition_point(|&(start, _)| start <= low);
                if idx == 0 {
                    return false;
                }
                let (start, len_m1) = runs[idx - 1];
                u32::from(low) <= u32::from(start) + u32::from(len_m1)
            }
            Self::Bitset(bits) => {
                let idx = usize::from(low);
                (bits[idx / 64] & (1u64 << (idx % 64))) != 0
            }
        }
    }

    fn push_all(&self, hi_prefix: u32, out: &mut Vec<u32>) {
        match self {
            Self::Array(a) => {
                for &v in a {
                    out.push(hi_prefix | u32::from(v));
                }
            }
            Self::Run(runs) => {
                for &(start, len_m1) in runs {
                    let end = u32::from(start) + u32::from(len_m1);
                    for low in u32::from(start)..=end {
                        out.push(hi_prefix | low);
                    }
                }
            }
            Self::Bitset(bits) => {
                for (w_idx, &word) in bits.iter().enumerate() {
                    let mut w = word;
                    let base = (w_idx * 64) as u32;
                    while w != 0 {
                        let tz = w.trailing_zeros();
                        out.push(hi_prefix | (base + tz));
                        w &= w - 1;
                    }
                }
            }
        }
    }

    fn push_lows(&self, out: &mut Vec<u16>) {
        match self {
            Self::Array(a) => out.extend_from_slice(a),
            Self::Run(runs) => {
                for &(start, len_m1) in runs {
                    let end = u32::from(start) + u32::from(len_m1);
                    for low in u32::from(start)..=end {
                        out.push(low as u16);
                    }
                }
            }
            Self::Bitset(bits) => {
                for (w_idx, &word) in bits.iter().enumerate() {
                    let mut w = word;
                    let base = (w_idx * 64) as u16;
                    while w != 0 {
                        let tz = w.trailing_zeros() as u16;
                        out.push(base + tz);
                        w &= w - 1;
                    }
                }
            }
        }
    }

    fn intersect(&self, other: &Self) -> Option<Self> {
        match (self, other) {
            (Self::Bitset(a), Self::Bitset(b)) => {
                let mut lows = Vec::new();
                for w_idx in 0..ROARING_BITSET_WORDS {
                    let mut w = a[w_idx] & b[w_idx];
                    let base = (w_idx * 64) as u16;
                    while w != 0 {
                        let tz = w.trailing_zeros() as u16;
                        lows.push(base + tz);
                        w &= w - 1;
                    }
                }
                (!lows.is_empty()).then(|| Self::from_sorted_lows(&lows))
            }
            (Self::Array(a), other) => {
                let mut lows = Vec::new();
                for &v in a {
                    if other.contains(v) {
                        lows.push(v);
                    }
                }
                (!lows.is_empty()).then(|| Self::from_sorted_lows(&lows))
            }
            (other, Self::Array(b)) => {
                let mut lows = Vec::new();
                for &v in b {
                    if other.contains(v) {
                        lows.push(v);
                    }
                }
                (!lows.is_empty()).then(|| Self::from_sorted_lows(&lows))
            }
            (Self::Run(ra), Self::Run(rb)) => {
                let mut lows = Vec::new();
                let (mut i, mut j) = (0usize, 0usize);
                while i < ra.len() && j < rb.len() {
                    let a_start = u32::from(ra[i].0);
                    let a_end = a_start + u32::from(ra[i].1);
                    let b_start = u32::from(rb[j].0);
                    let b_end = b_start + u32::from(rb[j].1);
                    let lo = a_start.max(b_start);
                    let hi = a_end.min(b_end);
                    if lo <= hi {
                        for v in lo..=hi {
                            lows.push(v as u16);
                        }
                    }
                    if a_end < b_end {
                        i += 1;
                    } else {
                        j += 1;
                    }
                }
                (!lows.is_empty()).then(|| Self::from_sorted_lows(&lows))
            }
            (Self::Run(runs), Self::Bitset(bits)) | (Self::Bitset(bits), Self::Run(runs)) => {
                let mut lows = Vec::new();
                for &(start, len_m1) in runs {
                    let end = u32::from(start) + u32::from(len_m1);
                    for low in u32::from(start)..=end {
                        let idx = low as usize;
                        if (bits[idx / 64] & (1u64 << (idx % 64))) != 0 {
                            lows.push(low as u16);
                        }
                    }
                }
                (!lows.is_empty()).then(|| Self::from_sorted_lows(&lows))
            }
        }
    }

    fn union(&self, other: &Self) -> Self {
        let mut a = Vec::with_capacity(self.len());
        let mut b = Vec::with_capacity(other.len());
        self.push_lows(&mut a);
        other.push_lows(&mut b);
        let mut merged = Vec::with_capacity(a.len() + b.len());
        let (mut i, mut j) = (0usize, 0usize);
        while i < a.len() && j < b.len() {
            match a[i].cmp(&b[j]) {
                std::cmp::Ordering::Less => {
                    merged.push(a[i]);
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    merged.push(b[j]);
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
                    merged.push(a[i]);
                    i += 1;
                    j += 1;
                }
            }
        }
        merged.extend_from_slice(&a[i..]);
        merged.extend_from_slice(&b[j..]);
        Self::from_sorted_lows(&merged)
    }

    fn encode_into(&self, enc: &mut Encoder) {
        match self {
            Self::Array(a) => {
                enc.put_u8(CONTAINER_ARRAY);
                enc.put_u32(a.len() as u32);
                for &v in a {
                    enc.put_u16(v);
                }
            }
            Self::Run(runs) => {
                enc.put_u8(CONTAINER_RUN);
                enc.put_u32(runs.len() as u32);
                for &(start, len_m1) in runs {
                    enc.put_u16(start);
                    enc.put_u16(len_m1);
                }
            }
            Self::Bitset(bits) => {
                enc.put_u8(CONTAINER_BITSET);
                for &w in bits.iter() {
                    enc.put_u64(w);
                }
            }
        }
    }

    fn decode_from(dec: &mut Decoder<'_>) -> Result<Self, ArrayError> {
        let tag = dec.get_u8()?;
        let container = match tag {
            CONTAINER_ARRAY => {
                let n = dec.get_u32()? as usize;
                if n == 0 || n > ROARING_ARRAY_MAX {
                    return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
                }
                check_alloc_budget(dec, n, ROARING_ARRAY_MAX, 2)?;
                let mut vals = Vec::with_capacity(n);
                let mut prev: Option<u16> = None;
                for _ in 0..n {
                    let v = dec.get_u16()?;
                    if let Some(p) = prev
                        && v <= p
                    {
                        return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
                    }
                    prev = Some(v);
                    vals.push(v);
                }
                Self::Array(vals)
            }
            CONTAINER_RUN => {
                let n = dec.get_u32()? as usize;
                if n == 0 || n > 32_768 {
                    return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
                }
                check_alloc_budget(dec, n, 32_768, 4)?;
                let mut runs = Vec::with_capacity(n);
                let mut prev_end: Option<u32> = None;
                for _ in 0..n {
                    let start = dec.get_u16()?;
                    let len_m1 = dec.get_u16()?;
                    let end = u32::from(start) + u32::from(len_m1);
                    if end > 65_535 {
                        return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
                    }
                    if let Some(pe) = prev_end
                        && u32::from(start) <= pe + 1
                    {
                        return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
                    }
                    prev_end = Some(end);
                    runs.push((start, len_m1));
                }
                Self::Run(runs)
            }
            CONTAINER_BITSET => {
                check_alloc_budget(dec, ROARING_BITSET_WORDS, ROARING_BITSET_WORDS, 8)?;
                let mut bits = Box::new([0u64; ROARING_BITSET_WORDS]);
                let mut pop = 0usize;
                for slot in bits.iter_mut() {
                    let w = dec.get_u64()?;
                    pop += w.count_ones() as usize;
                    *slot = w;
                }
                if pop <= ROARING_ARRAY_MAX {
                    return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
                }
                Self::Bitset(bits)
            }
            _ => return Err(ArrayError::Codec(CodecError::NonCanonicalOrder)),
        };
        // Enforce that the serialized container kind matches canonical container selection.
        let mut lows = Vec::with_capacity(container.len());
        container.push_lows(&mut lows);
        if Self::from_sorted_lows(&lows) != container {
            return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
        }
        Ok(container)
    }
}

/// 16-bit chunked Roaring bitmap over strictly ascending `u32` document IDs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoaringBitmap {
    chunks: Vec<(u16, RoaringContainer)>,
    len: u32,
}

impl RoaringBitmap {
    /// Builds a canonical [`RoaringBitmap`] from strictly ascending `u32` document IDs.
    ///
    /// # Errors
    /// Returns [`ArrayError::InvalidPostingRun`] when `ids` is empty, exceeds [`MAX_DOCS_PER_RUN`],
    /// or is not strictly increasing.
    pub fn from_sorted_unique(ids: &[u32]) -> Result<Self, ArrayError> {
        if ids.is_empty() {
            return Err(invalid("Roaring posting list must be non-empty"));
        }
        if ids.len() > MAX_DOCS_PER_RUN {
            return Err(ArrayError::Codec(CodecError::LengthOutOfBounds {
                len: ids.len(),
                max: MAX_DOCS_PER_RUN,
            }));
        }
        let mut chunks = Vec::new();
        let mut current_hi = (ids[0] >> 16) as u16;
        let mut lows = vec![(ids[0] & 0xFFFF) as u16];
        let mut prev = ids[0];
        for &id in &ids[1..] {
            if id <= prev {
                return Err(invalid(format!(
                    "posting IDs not strictly ascending: {id} after {prev}"
                )));
            }
            prev = id;
            let hi = (id >> 16) as u16;
            let low = (id & 0xFFFF) as u16;
            if hi != current_hi {
                chunks.push((current_hi, RoaringContainer::from_sorted_lows(&lows)));
                lows.clear();
                current_hi = hi;
            }
            lows.push(low);
        }
        chunks.push((current_hi, RoaringContainer::from_sorted_lows(&lows)));
        Ok(Self {
            chunks,
            len: ids.len() as u32,
        })
    }

    /// Number of document IDs in this bitmap.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len as usize
    }

    /// Always `false` for valid bitmaps.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Encoded payload byte footprint.
    #[must_use]
    pub fn encoded_bytes(&self) -> usize {
        1 + 4
            + self
                .chunks
                .iter()
                .map(|(_, c)| 2 + c.encoded_bytes())
                .sum::<usize>()
    }

    /// Membership query in O(log chunks).
    #[must_use]
    pub fn contains(&self, doc_id: u32) -> bool {
        let hi = (doc_id >> 16) as u16;
        let low = (doc_id & 0xFFFF) as u16;
        self.chunks
            .binary_search_by_key(&hi, |&(k, _)| k)
            .ok()
            .is_some_and(|idx| self.chunks[idx].1.contains(low))
    }

    /// Computes the exact intersection of two [`RoaringBitmap`]s.
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Vec<u32> {
        let mut out = Vec::new();
        let (mut i, mut j) = (0usize, 0usize);
        while i < self.chunks.len() && j < other.chunks.len() {
            let (ka, ca) = &self.chunks[i];
            let (kb, cb) = &other.chunks[j];
            match ka.cmp(kb) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    if let Some(inter) = ca.intersect(cb) {
                        inter.push_all(u32::from(*ka) << 16, &mut out);
                    }
                    i += 1;
                    j += 1;
                }
            }
        }
        out
    }

    /// Computes the exact union of two [`RoaringBitmap`]s.
    #[must_use]
    pub fn union(&self, other: &Self) -> Vec<u32> {
        let mut out = Vec::new();
        let (mut i, mut j) = (0usize, 0usize);
        while i < self.chunks.len() && j < other.chunks.len() {
            let (ka, ca) = &self.chunks[i];
            let (kb, cb) = &other.chunks[j];
            match ka.cmp(kb) {
                std::cmp::Ordering::Less => {
                    ca.push_all(u32::from(*ka) << 16, &mut out);
                    i += 1;
                }
                std::cmp::Ordering::Greater => {
                    cb.push_all(u32::from(*kb) << 16, &mut out);
                    j += 1;
                }
                std::cmp::Ordering::Equal => {
                    let merged = ca.union(cb);
                    merged.push_all(u32::from(*ka) << 16, &mut out);
                    i += 1;
                    j += 1;
                }
            }
        }
        while i < self.chunks.len() {
            let (ka, ca) = &self.chunks[i];
            ca.push_all(u32::from(*ka) << 16, &mut out);
            i += 1;
        }
        while j < other.chunks.len() {
            let (kb, cb) = &other.chunks[j];
            cb.push_all(u32::from(*kb) << 16, &mut out);
            j += 1;
        }
        out
    }

    /// Materializes all document IDs in strictly ascending order.
    #[must_use]
    pub fn to_vec(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity(self.len as usize);
        for (hi, container) in &self.chunks {
            container.push_all(u32::from(*hi) << 16, &mut out);
        }
        out
    }

    fn encode_into(&self, enc: &mut Encoder) {
        enc.put_u32(self.chunks.len() as u32);
        for (hi, container) in &self.chunks {
            enc.put_u16(*hi);
            container.encode_into(enc);
        }
    }

    fn decode_from(dec: &mut Decoder<'_>) -> Result<Self, ArrayError> {
        let chunk_count = dec.get_u32()? as usize;
        if chunk_count == 0 {
            return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
        }
        // Each chunk uses at least 2 (hi) + 1 (tag) + 4 (len) = 7 bytes.
        check_alloc_budget(dec, chunk_count, 65_536, 7)?;
        let mut chunks = Vec::with_capacity(chunk_count);
        let mut prev_hi: Option<u16> = None;
        let mut total_len = 0usize;
        for _ in 0..chunk_count {
            let hi = dec.get_u16()?;
            if let Some(p) = prev_hi
                && hi <= p
            {
                return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
            }
            prev_hi = Some(hi);
            let container = RoaringContainer::decode_from(dec)?;
            total_len = total_len.saturating_add(container.len());
            if total_len > MAX_DOCS_PER_RUN {
                return Err(ArrayError::Codec(CodecError::LengthOutOfBounds {
                    len: total_len,
                    max: MAX_DOCS_PER_RUN,
                }));
            }
            chunks.push((hi, container));
        }
        Ok(Self {
            chunks,
            len: total_len as u32,
        })
    }
}

/// Adaptive lossless posting list storing either a [`RoaringBitmap`] or an [`EliasFanoList`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PostingList {
    Roaring(RoaringBitmap),
    EliasFano(EliasFanoList),
}

impl PostingList {
    /// Selects the smaller canonical representation between [`RoaringBitmap`] and [`EliasFanoList`].
    ///
    /// # Errors
    /// Returns [`ArrayError::InvalidPostingRun`] when `ids` is empty or not strictly ascending.
    pub fn from_sorted_unique(ids: &[u32]) -> Result<Self, ArrayError> {
        let roaring = RoaringBitmap::from_sorted_unique(ids)?;
        let ef = EliasFanoList::from_sorted_unique(ids)?;
        if roaring.encoded_bytes() <= ef.encoded_bytes() {
            Ok(Self::Roaring(roaring))
        } else {
            Ok(Self::EliasFano(ef))
        }
    }

    /// Explicitly encodes `ids` using [`EliasFanoList`].
    ///
    /// # Errors
    /// As [`EliasFanoList::from_sorted_unique`].
    pub fn from_elias_fano(ids: &[u32]) -> Result<Self, ArrayError> {
        Ok(Self::EliasFano(EliasFanoList::from_sorted_unique(ids)?))
    }

    /// Explicitly encodes `ids` using [`RoaringBitmap`].
    ///
    /// # Errors
    /// As [`RoaringBitmap::from_sorted_unique`].
    pub fn from_roaring(ids: &[u32]) -> Result<Self, ArrayError> {
        Ok(Self::Roaring(RoaringBitmap::from_sorted_unique(ids)?))
    }

    /// Number of document IDs in the posting list.
    #[must_use]
    pub const fn len(&self) -> usize {
        match self {
            Self::Roaring(r) => r.len(),
            Self::EliasFano(ef) => ef.len(),
        }
    }

    /// Always `false` for valid posting lists.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Exact membership query.
    #[must_use]
    pub fn contains(&self, doc_id: u32) -> bool {
        match self {
            Self::Roaring(r) => r.contains(doc_id),
            Self::EliasFano(ef) => ef.contains(doc_id),
        }
    }

    /// Materializes all document IDs in strictly ascending order.
    #[must_use]
    pub fn to_vec(&self) -> Vec<u32> {
        match self {
            Self::Roaring(r) => r.to_vec(),
            Self::EliasFano(ef) => ef.to_vec(),
        }
    }

    /// Computes exact sorted intersection with `other`.
    #[must_use]
    pub fn intersect(&self, other: &Self) -> Vec<u32> {
        match (self, other) {
            (Self::Roaring(a), Self::Roaring(b)) => a.intersect(b),
            _ => {
                let (smaller, larger) = if self.len() <= other.len() {
                    (self, other)
                } else {
                    (other, self)
                };
                let mut out = Vec::new();
                for id in smaller.to_vec() {
                    if larger.contains(id) {
                        out.push(id);
                    }
                }
                out
            }
        }
    }

    /// Computes exact sorted union with `other`.
    #[must_use]
    pub fn union(&self, other: &Self) -> Vec<u32> {
        match (self, other) {
            (Self::Roaring(a), Self::Roaring(b)) => a.union(b),
            _ => {
                let a = self.to_vec();
                let b = other.to_vec();
                let mut out = Vec::with_capacity(a.len() + b.len());
                let (mut i, mut j) = (0usize, 0usize);
                while i < a.len() && j < b.len() {
                    match a[i].cmp(&b[j]) {
                        std::cmp::Ordering::Less => {
                            out.push(a[i]);
                            i += 1;
                        }
                        std::cmp::Ordering::Greater => {
                            out.push(b[j]);
                            j += 1;
                        }
                        std::cmp::Ordering::Equal => {
                            out.push(a[i]);
                            i += 1;
                            j += 1;
                        }
                    }
                }
                out.extend_from_slice(&a[i..]);
                out.extend_from_slice(&b[j..]);
                out
            }
        }
    }

    fn encode_into(&self, enc: &mut Encoder) {
        match self {
            Self::Roaring(r) => {
                enc.put_u8(ENC_ROARING);
                r.encode_into(enc);
            }
            Self::EliasFano(ef) => {
                enc.put_u8(ENC_ELIAS_FANO);
                ef.encode_into(enc);
            }
        }
    }

    fn decode_from(dec: &mut Decoder<'_>) -> Result<Self, ArrayError> {
        match dec.get_u8()? {
            ENC_ROARING => Ok(Self::Roaring(RoaringBitmap::decode_from(dec)?)),
            ENC_ELIAS_FANO => Ok(Self::EliasFano(EliasFanoList::decode_from(dec)?)),
            _ => Err(ArrayError::Codec(CodecError::NonCanonicalOrder)),
        }
    }
}

/// One term's sorted posting list inside a [`PostingRun`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermPosting {
    pub term: String,
    pub postings: PostingList,
}

/// Immutable `FMT-POSTIDX-1` sorted posting run scoped to a single confidentiality wall.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PostingRun {
    run_id: u64,
    wall_tag: String,
    doc_ids: Vec<u32>,
    doc_lengths: Vec<u16>,
    total_tokens: u64,
    entries: Vec<TermPosting>,
    merkle_root: Digest32,
}

fn compute_run_merkle_root(
    run_id: u64,
    wall_tag: &str,
    doc_ids: &[u32],
    doc_lengths: &[u16],
    total_tokens: u64,
    entries: &[TermPosting],
) -> Digest32 {
    let mut enc = Encoder::default();
    enc.put_fixed(b"FMNE-POSTIDX-V1-MERKLE");
    enc.put_u64(run_id);
    enc.put_str(wall_tag);
    enc.put_u32(doc_ids.len() as u32);
    enc.put_u64(total_tokens);
    let mut doc_enc = Encoder::default();
    for (&id, &len) in doc_ids.iter().zip(doc_lengths) {
        doc_enc.put_u32(id);
        doc_enc.put_u16(len);
    }
    let doc_bytes = doc_enc.finish();
    enc.put_fixed(&blake3_hash(&doc_bytes).0);
    enc.put_u32(entries.len() as u32);
    for entry in entries {
        let mut leaf = Encoder::default();
        leaf.put_str(&entry.term);
        entry.postings.encode_into(&mut leaf);
        let leaf_bytes = leaf.finish();
        enc.put_fixed(&blake3_hash(&leaf_bytes).0);
    }
    blake3_hash(&enc.finish())
}

/// Checks that every document ID in `postings` exists in strictly ascending `doc_ids`.
fn postings_subset_of_docs(postings: &PostingList, doc_ids: &[u32]) -> bool {
    let p_len = postings.len();
    if p_len > doc_ids.len() {
        return false;
    }
    if p_len == 0 {
        return true;
    }
    let first_doc = doc_ids[0];
    let last_doc = doc_ids[doc_ids.len() - 1];
    let is_contiguous = u64::from(last_doc) - u64::from(first_doc) + 1 == doc_ids.len() as u64;
    if is_contiguous {
        // Fast check when `doc_ids` is a dense contiguous range `first_doc..=last_doc`:
        // every posting ID simply needs `first_doc <= id <= last_doc`.
        let (min_id, max_id) = match postings {
            PostingList::Roaring(r) => {
                let first_chunk = &r.chunks[0];
                let last_chunk = &r.chunks[r.chunks.len() - 1];
                let min_low = match &first_chunk.1 {
                    RoaringContainer::Array(a) => a[0],
                    RoaringContainer::Run(runs) => runs[0].0,
                    RoaringContainer::Bitset(bits) => {
                        let mut first_low = 0u16;
                        for (wi, &w) in bits.iter().enumerate() {
                            if w != 0 {
                                first_low = (wi * 64 + w.trailing_zeros() as usize) as u16;
                                break;
                            }
                        }
                        first_low
                    }
                };
                let max_low = match &last_chunk.1 {
                    RoaringContainer::Array(a) => a[a.len() - 1],
                    RoaringContainer::Run(runs) => {
                        let (s, l) = runs[runs.len() - 1];
                        s + l
                    }
                    RoaringContainer::Bitset(bits) => {
                        let mut last_low = 0u16;
                        for (wi, &w) in bits.iter().enumerate().rev() {
                            if w != 0 {
                                last_low = (wi * 64 + (63 - w.leading_zeros() as usize)) as u16;
                                break;
                            }
                        }
                        last_low
                    }
                };
                (
                    (u32::from(first_chunk.0) << 16) | u32::from(min_low),
                    (u32::from(last_chunk.0) << 16) | u32::from(max_low),
                )
            }
            PostingList::EliasFano(ef) => {
                let Some(min_id) = ef.get(0) else {
                    return false;
                };
                let Some(max_id) = ef.get(p_len - 1) else {
                    return false;
                };
                (min_id, max_id)
            }
        };
        return min_id >= first_doc && max_id <= last_doc;
    }
    // General sparse `doc_ids`: linear sorted two-pointer subset check.
    let ids = postings.to_vec();
    let mut di = 0usize;
    for id in ids {
        while di < doc_ids.len() && doc_ids[di] < id {
            di += 1;
        }
        if di >= doc_ids.len() || doc_ids[di] != id {
            return false;
        }
        di += 1;
    }
    true
}

impl PostingRun {
    /// Constructs a validated, canonically ordered [`PostingRun`] and computes its BLAKE3 Merkle root.
    ///
    /// # Errors
    /// Returns [`ArrayError::InvalidPostingRun`] or [`ArrayError::Codec`] when invariants fail.
    pub fn new(
        run_id: u64,
        wall_tag: String,
        doc_ids: Vec<u32>,
        doc_lengths: Vec<u16>,
        entries: Vec<TermPosting>,
    ) -> Result<Self, ArrayError> {
        if wall_tag.is_empty() || wall_tag.len() > MAX_TERM_BYTES {
            return Err(invalid(format!(
                "wall_tag byte length {} outside 1..={MAX_TERM_BYTES}",
                wall_tag.len()
            )));
        }
        if doc_ids.len() != doc_lengths.len() {
            return Err(invalid(format!(
                "doc_ids len {} != doc_lengths len {}",
                doc_ids.len(),
                doc_lengths.len()
            )));
        }
        if doc_ids.len() > MAX_DOCS_PER_RUN {
            return Err(ArrayError::Codec(CodecError::LengthOutOfBounds {
                len: doc_ids.len(),
                max: MAX_DOCS_PER_RUN,
            }));
        }
        if entries.len() > MAX_TERMS_PER_RUN {
            return Err(ArrayError::Codec(CodecError::LengthOutOfBounds {
                len: entries.len(),
                max: MAX_TERMS_PER_RUN,
            }));
        }
        for pair in doc_ids.windows(2) {
            if pair[1] <= pair[0] {
                return Err(invalid(format!(
                    "doc_ids not strictly ascending: {} after {}",
                    pair[1], pair[0]
                )));
            }
        }
        let mut prev_term: Option<&str> = None;
        for entry in &entries {
            if entry.term.is_empty() || entry.term.len() > MAX_TERM_BYTES {
                return Err(invalid(format!(
                    "term byte length {} outside 1..={MAX_TERM_BYTES}",
                    entry.term.len()
                )));
            }
            if let Some(pt) = prev_term
                && entry.term.as_str() <= pt
            {
                return Err(invalid(format!(
                    "terms not strictly ascending: '{}' after '{pt}'",
                    entry.term
                )));
            }
            if !postings_subset_of_docs(&entry.postings, &doc_ids) {
                return Err(invalid(format!(
                    "term '{}' postings reference document ID(s) not present in run doc_ids",
                    entry.term
                )));
            }
            prev_term = Some(&entry.term);
        }
        let total_tokens: u64 = doc_lengths.iter().map(|&l| u64::from(l)).sum();
        let merkle_root = compute_run_merkle_root(
            run_id,
            &wall_tag,
            &doc_ids,
            &doc_lengths,
            total_tokens,
            &entries,
        );
        Ok(Self {
            run_id,
            wall_tag,
            doc_ids,
            doc_lengths,
            total_tokens,
            entries,
            merkle_root,
        })
    }

    /// Monotonic run identifier within a wall.
    #[must_use]
    pub const fn run_id(&self) -> u64 {
        self.run_id
    }

    /// Confidentiality wall identifier owning this run.
    #[must_use]
    pub fn wall_tag(&self) -> &str {
        &self.wall_tag
    }

    /// Sorted document IDs stored in this run.
    #[must_use]
    pub fn doc_ids(&self) -> &[u32] {
        &self.doc_ids
    }

    /// Token count per document aligned with [`Self::doc_ids`].
    #[must_use]
    pub fn doc_lengths(&self) -> &[u16] {
        &self.doc_lengths
    }

    /// Total document count in this run.
    #[must_use]
    pub fn doc_count(&self) -> usize {
        self.doc_ids.len()
    }

    /// Sum of [`Self::doc_lengths`].
    #[must_use]
    pub const fn total_tokens(&self) -> u64 {
        self.total_tokens
    }

    /// Sorted term posting entries.
    #[must_use]
    pub fn entries(&self) -> &[TermPosting] {
        &self.entries
    }

    /// Binary searches for `term`'s posting list in this run.
    #[must_use]
    pub fn find_term(&self, term: &str) -> Option<&PostingList> {
        self.entries
            .binary_search_by(|e| e.term.as_str().cmp(term))
            .ok()
            .map(|idx| &self.entries[idx].postings)
    }

    /// Looks up a document's token length by `doc_id` in O(log docs).
    #[must_use]
    pub fn doc_length(&self, doc_id: u32) -> Option<u16> {
        self.doc_ids
            .binary_search(&doc_id)
            .ok()
            .map(|idx| self.doc_lengths[idx])
    }

    /// BLAKE3 Merkle root committing to all run metadata and term postings.
    #[must_use]
    pub const fn merkle_root(&self) -> Digest32 {
        self.merkle_root
    }

    /// Serializes this run as a canonical `FMNE` + `PIDX` v1 + CRC32C frame.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut enc = Encoder::new_frame(TAG_POSTIDX, FMT_POSTIDX_V1);
        enc.put_u64(self.run_id);
        enc.put_str(&self.wall_tag);
        enc.put_u32(self.doc_ids.len() as u32);
        enc.put_u64(self.total_tokens);
        // Delta-encode strictly ascending doc_ids compactly when large, or direct LE u32 + u16.
        for (&id, &len) in self.doc_ids.iter().zip(&self.doc_lengths) {
            enc.put_u32(id);
            enc.put_u16(len);
        }
        enc.put_u32(self.entries.len() as u32);
        for entry in &self.entries {
            enc.put_str(&entry.term);
            entry.postings.encode_into(&mut enc);
        }
        enc.put_fixed(&self.merkle_root.0);
        enc.finish()
    }

    /// Decodes and strictly verifies a canonical `FMT-POSTIDX-1` binary frame.
    ///
    /// Enforces CRC32C, `Decoder::remaining()` pre-allocation OOM guards, strict ordering,
    /// canonical sub-encodings, and BLAKE3 Merkle root parity.
    ///
    /// # Errors
    /// Returns [`ArrayError::Codec`] or [`ArrayError::InvalidPostingRun`] on any violation.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ArrayError> {
        let mut dec = Decoder::open_frame(bytes, TAG_POSTIDX, FMT_POSTIDX_V1, FMT_POSTIDX_V1)?;
        let run_id = dec.get_u64()?;
        let wall_tag = dec.get_str(MAX_TERM_BYTES)?.to_string();
        if wall_tag.is_empty() {
            return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
        }
        let doc_count = dec.get_u32()? as usize;
        let total_tokens = dec.get_u64()?;
        check_alloc_budget(&dec, doc_count, MAX_DOCS_PER_RUN, 6)?;
        let mut doc_ids = Vec::with_capacity(doc_count);
        let mut doc_lengths = Vec::with_capacity(doc_count);
        let mut prev_doc: Option<u32> = None;
        let mut sum_tokens = 0u64;
        for _ in 0..doc_count {
            let id = dec.get_u32()?;
            let len = dec.get_u16()?;
            if let Some(p) = prev_doc
                && id <= p
            {
                return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
            }
            prev_doc = Some(id);
            sum_tokens = sum_tokens.saturating_add(u64::from(len));
            doc_ids.push(id);
            doc_lengths.push(len);
        }
        if sum_tokens != total_tokens {
            return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
        }

        let term_count = dec.get_u32()? as usize;
        // Minimum bytes per term entry: 4 (str len) + 1 (char) + 1 (enc tag) + 4 (count) = 10 bytes.
        check_alloc_budget(&dec, term_count, MAX_TERMS_PER_RUN, 10)?;
        let mut entries = Vec::with_capacity(term_count);
        let mut prev_term: Option<String> = None;
        for _ in 0..term_count {
            let term = dec.get_str(MAX_TERM_BYTES)?.to_string();
            if term.is_empty() {
                return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
            }
            if let Some(ref pt) = prev_term
                && term <= *pt
            {
                return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
            }
            let postings = PostingList::decode_from(&mut dec)?;
            if !postings_subset_of_docs(&postings, &doc_ids) {
                return Err(ArrayError::Codec(CodecError::NonCanonicalOrder));
            }
            prev_term = Some(term.clone());
            entries.push(TermPosting { term, postings });
        }

        let stored_root = Digest32(dec.get_fixed::<32>()?);
        dec.finish()?;

        let computed_root = compute_run_merkle_root(
            run_id,
            &wall_tag,
            &doc_ids,
            &doc_lengths,
            total_tokens,
            &entries,
        );
        if computed_root != stored_root {
            return Err(invalid(format!(
                "FMT-POSTIDX-1 Merkle root mismatch: computed {} != stored {}",
                computed_root.to_hex(),
                stored_root.to_hex()
            )));
        }

        Ok(Self {
            run_id,
            wall_tag,
            doc_ids,
            doc_lengths,
            total_tokens,
            entries,
            merkle_root: stored_root,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elias_fano_and_roaring_roundtrip_intersect_and_union() {
        let a: Vec<u32> = (0..5_000).map(|i| i * 3 + 1).collect();
        let b: Vec<u32> = (0..5_000).map(|i| i * 5 + 1).collect();

        let ef_a = PostingList::from_elias_fano(&a).unwrap();
        let ef_b = PostingList::from_elias_fano(&b).unwrap();
        assert_eq!(ef_a.to_vec(), a);
        assert_eq!(ef_b.to_vec(), b);
        assert!(ef_a.contains(3001));
        assert!(!ef_a.contains(3002));

        let r_a = PostingList::from_roaring(&a).unwrap();
        let r_b = PostingList::from_roaring(&b).unwrap();
        assert_eq!(r_a.to_vec(), a);
        assert_eq!(r_b.to_vec(), b);

        // Intersection of 3k+1 and 5m+1 is 15t+1 up to min(max(a), max(b)).
        let expected_inter: Vec<u32> = a
            .iter()
            .copied()
            .filter(|x| b.binary_search(x).is_ok())
            .collect();
        assert_eq!(ef_a.intersect(&ef_b), expected_inter);
        assert_eq!(r_a.intersect(&r_b), expected_inter);
        assert_eq!(ef_a.intersect(&r_b), expected_inter);

        let mut expected_union = a.clone();
        expected_union.extend_from_slice(&b);
        expected_union.sort_unstable();
        expected_union.dedup();
        assert_eq!(ef_a.union(&ef_b), expected_union);
        assert_eq!(r_a.union(&r_b), expected_union);

        // Dense bitset container (> 4096 non-adjacent items in one 16-bit chunk).
        let dense_alt: Vec<u32> = (0..10_000).map(|i| i * 2).collect();
        let r_dense = RoaringBitmap::from_sorted_unique(&dense_alt).unwrap();
        assert!(matches!(r_dense.chunks[0].1, RoaringContainer::Bitset(_)));
        assert_eq!(r_dense.to_vec(), dense_alt);
        assert!(r_dense.contains(4000));
        assert!(!r_dense.contains(4001));

        // Contiguous run container (1,000,000 consecutive docs compresses to 16 runs = tiny!).
        let million: Vec<u32> = (0..1_000_000).collect();
        let r_mil = RoaringBitmap::from_sorted_unique(&million).unwrap();
        assert_eq!(r_mil.len(), 1_000_000);
        assert!(
            r_mil.encoded_bytes() < 512,
            "1M run should be < 512 bytes, got {}",
            r_mil.encoded_bytes()
        );
        assert!(r_mil.contains(999_999));
        assert!(!r_mil.contains(1_000_000));
    }

    #[test]
    fn postidx_wire_roundtrip_tamper_and_oom_refusals() {
        let docs: Vec<u32> = (0..500).collect();
        let lens: Vec<u16> = vec![4; 500];
        let run = PostingRun::new(
            7,
            "public".to_string(),
            docs.clone(),
            lens,
            vec![
                TermPosting {
                    term: "basalt".to_string(),
                    postings: PostingList::from_roaring(&docs).unwrap(),
                },
                TermPosting {
                    term: "granite".to_string(),
                    postings: PostingList::from_elias_fano(
                        &(0..500).step_by(2).collect::<Vec<_>>(),
                    )
                    .unwrap(),
                },
            ],
        )
        .unwrap();

        let bytes = run.to_bytes();
        let decoded = PostingRun::from_bytes(&bytes).unwrap();
        assert_eq!(decoded, run);
        assert_eq!(decoded.to_bytes(), bytes);

        // Single-bit flip must refuse via CRC32C mismatch.
        let mut flipped = bytes.clone();
        flipped[20] ^= 0x01;
        assert!(matches!(
            PostingRun::from_bytes(&flipped),
            Err(ArrayError::Codec(CodecError::CrcMismatch { .. }))
        ));

        // Valid CRC32C frame with tampered Merkle root refuses cleanly.
        let mut bad_enc = Encoder::new_frame(TAG_POSTIDX, FMT_POSTIDX_V1);
        let payload_len = bytes.len() - 4 - 10; // strip 10-byte header and 4-byte CRC
        let mut body = bytes[10..10 + payload_len].to_vec();
        let last = body.len() - 1;
        body[last] ^= 0xFF; // flip last byte of Merkle root
        bad_enc.put_fixed(&body);
        let bad_frame = bad_enc.finish();
        assert!(matches!(
            PostingRun::from_bytes(&bad_frame),
            Err(ArrayError::InvalidPostingRun { .. })
        ));

        // Hostile OOM doc_count (10_000_000) in tiny valid-CRC frame refuses without allocating.
        let mut oom_enc = Encoder::new_frame(TAG_POSTIDX, FMT_POSTIDX_V1);
        oom_enc.put_u64(1);
        oom_enc.put_str("public");
        oom_enc.put_u32(10_000_000);
        oom_enc.put_u64(0);
        let oom_frame = oom_enc.finish();
        assert!(matches!(
            PostingRun::from_bytes(&oom_frame),
            Err(ArrayError::Codec(CodecError::UnexpectedEof { .. }))
        ));

        // Phantom doc_id inside postings that does not exist in `doc_ids` must be refused both on
        // construction and on wire decode.
        let phantom_err = PostingRun::new(
            8,
            "public".to_string(),
            vec![0, 1, 2],
            vec![1, 1, 1],
            vec![TermPosting {
                term: "phantom".to_string(),
                postings: PostingList::from_roaring(&[0, 999]).unwrap(),
            }],
        )
        .unwrap_err();
        assert!(matches!(phantom_err, ArrayError::InvalidPostingRun { .. }));

        // Sparse non-contiguous `doc_ids` with valid subset succeeds, out-of-set ID refuses.
        let sparse_ok = PostingRun::new(
            9,
            "public".to_string(),
            vec![10, 20, 30],
            vec![2, 2, 2],
            vec![TermPosting {
                term: "ore".to_string(),
                postings: PostingList::from_elias_fano(&[10, 30]).unwrap(),
            }],
        )
        .unwrap();
        assert_eq!(
            PostingRun::from_bytes(&sparse_ok.to_bytes()).unwrap(),
            sparse_ok
        );
        assert!(
            PostingRun::new(
                10,
                "public".to_string(),
                vec![10, 20, 30],
                vec![2, 2, 2],
                vec![TermPosting {
                    term: "ore".to_string(),
                    postings: PostingList::from_roaring(&[10, 15]).unwrap(),
                }],
            )
            .is_err()
        );
    }
}
