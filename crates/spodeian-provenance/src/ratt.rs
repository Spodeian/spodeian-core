#![forbid(unsafe_code)]
//! Zero-Copy Binary Attribution & Causal Influence Dictionary ("RATT").
//!
//! Supports reading both RATT v1 (RainAI legacy 36-byte index records) and RATT v2
//! (54-byte index records with creator/host-uploader/submitter roles, intent, source URL,
//! and precomputed TracIn training-data influence entries).
//!
//! All reads are zero-copy over `&[u8]` with checked arithmetic, safe for `wasm32`.

use crate::{LedgerEntry, LedgerRecord, SubmissionIntent, active_records};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Magic bytes identifying a Binary Attribution Dictionary ("RATT").
pub const DICTIONARY_MAGIC: &[u8; 4] = b"RATT";

/// RATT format version 1 (legacy 36-byte entries, no influence table).
pub const RATT_V1_VERSION: u16 = 1;
/// RATT format version 2 (54-byte role/intent entries + 16-byte TracIn influence entries).
pub const RATT_V2_VERSION: u16 = 2;

/// Fixed byte size of the v1 header (`magic[4] + version[2] + entry_count[4]`).
pub const HEADER_V1_SIZE: usize = 10;
/// Fixed byte size of each v1 index entry.
pub const ENTRY_V1_SIZE: usize = 36;

/// Fixed byte size of the v2 header:
/// `magic[4] + version[2] + flags[2] + entry_count[4] + influence_count[4] + reserved[4]`.
pub const HEADER_V2_SIZE: usize = 20;
/// Fixed byte size of each v2 index entry:
/// `sha_prefix[16] + license_tier[1] + flags[1] + creator(4+2) + license(4+2) + category(4+2) + host_uploader(4+2) + submitter(4+2) + source_url(4+2)`.
pub const ENTRY_V2_SIZE: usize = 54;
/// Fixed byte size of each v2 TracIn influence entry:
/// `entry_index[4] + probe_off[4] + probe_len[2] + checkpoint_count[2] + score_f32[4]`.
pub const INFLUENCE_V2_SIZE: usize = 16;

const FLAG_SUBMITTER_OPT_IN: u8 = 0x01;
const FLAG_INTENT_SHIFT: u8 = 1;
const FLAG_INTENT_MASK: u8 = 0b11 << FLAG_INTENT_SHIFT;

const fn encode_intent(intent: SubmissionIntent) -> u8 {
    match intent {
        SubmissionIntent::Grant => 0,
        SubmissionIntent::ShowOnly => 1,
        SubmissionIntent::LinkSuggestion => 2,
    }
}

const fn decode_intent(flags: u8) -> SubmissionIntent {
    match (flags & FLAG_INTENT_MASK) >> FLAG_INTENT_SHIFT {
        1 => SubmissionIntent::ShowOnly,
        2 => SubmissionIntent::LinkSuggestion,
        _ => SubmissionIntent::Grant,
    }
}

/// Plain input record used to compile RATT v2 binary dictionaries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RattRecordInput {
    /// SHA-256 of the asset, in hex.
    pub sha256_hex: String,
    /// Who made the asset.
    pub creator: String,
    /// License of the asset.
    pub license: String,
    /// Caller-defined license tier.
    pub license_tier: u8,
    /// Category label; from a ledger, the record's `surface`.
    pub category: String,
    /// Who uploaded it where it is hosted.
    #[serde(default)]
    pub host_uploader: Option<String>,
    /// Who submitted it.
    #[serde(default)]
    pub submitter: Option<String>,
    /// Whether the submitter asked to be credited.
    #[serde(default)]
    pub submitter_credit_opt_in: bool,
    /// Where it came from.
    #[serde(default)]
    pub source_url: Option<String>,
    /// What the submitter allows.
    #[serde(default)]
    pub intent: SubmissionIntent,
}

/// Plain TracIn influence record associated with an asset by SHA-256 hex digest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RattInfluenceInput {
    /// SHA-256 of the asset, in hex.
    pub sha256_hex: String,
    /// Output the influence was measured on.
    pub probe_label: String,
    /// TracIn influence score.
    pub score: f32,
    /// Checkpoints the score was summed over.
    pub checkpoint_count: u16,
}

/// Zero-allocation borrowed reference to a RATT v1 or v2 attribution entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RattEntryRef<'a> {
    /// First 16 bytes of the asset's SHA-256.
    pub sha_prefix: &'a [u8; 16],
    /// Caller-defined license tier.
    pub license_tier: u8,
    /// What the submitter allows.
    pub intent: SubmissionIntent,
    /// Whether the submitter asked to be credited.
    pub submitter_credit_opt_in: bool,
    /// Who made the asset.
    pub creator: &'a str,
    /// License of the asset.
    pub license: &'a str,
    /// Category label; from a ledger, the record's `surface`.
    pub category: &'a str,
    /// Who uploaded it where it is hosted.
    pub host_uploader: Option<&'a str>,
    /// Who submitted it; present only if they opted into credit.
    pub submitter: Option<&'a str>,
    /// Where it came from.
    pub source_url: Option<&'a str>,
}

/// Zero-allocation borrowed reference to a RATT v2 TracIn influence entry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RattInfluenceRef<'a> {
    /// Index of the asset's entry.
    pub entry_index: u32,
    /// Output the influence was measured on.
    pub probe_label: &'a str,
    /// TracIn influence score.
    pub score: f32,
    /// Checkpoints the score was summed over.
    pub checkpoint_count: u16,
}

/// Zero-copy reader over a contiguous RATT v1 or v2 binary slice.
#[derive(Debug, Clone, Copy)]
pub struct RattDictionary<'a> {
    data: &'a [u8],
    version: u16,
    header_size: usize,
    entry_size: usize,
    num_entries: usize,
    influence_table_offset: usize,
    num_influences: usize,
    string_table_offset: usize,
}

/// Alias matching RainAI's existing `BinaryAttributionDictionary` name.
pub type BinaryAttributionDictionary<'a> = RattDictionary<'a>;

impl<'a> RattDictionary<'a> {
    /// Mounts and validates a RATT v1 or v2 binary slice without heap allocations.
    #[must_use]
    pub fn new(data: &'a [u8]) -> Option<Self> {
        if data.len() < HEADER_V1_SIZE || &data[0..4] != DICTIONARY_MAGIC {
            return None;
        }
        let version = u16::from_le_bytes([data[4], data[5]]);
        match version {
            RATT_V1_VERSION => {
                let num_entries = u32::from_le_bytes([data[6], data[7], data[8], data[9]]) as usize;
                let table_bytes = num_entries.checked_mul(ENTRY_V1_SIZE)?;
                let string_table_offset = HEADER_V1_SIZE.checked_add(table_bytes)?;
                if data.len() < string_table_offset {
                    return None;
                }
                Some(Self {
                    data,
                    version,
                    header_size: HEADER_V1_SIZE,
                    entry_size: ENTRY_V1_SIZE,
                    num_entries,
                    influence_table_offset: string_table_offset,
                    num_influences: 0,
                    string_table_offset,
                })
            }
            RATT_V2_VERSION => {
                if data.len() < HEADER_V2_SIZE {
                    return None;
                }
                let num_entries =
                    u32::from_le_bytes([data[8], data[9], data[10], data[11]]) as usize;
                let num_influences =
                    u32::from_le_bytes([data[12], data[13], data[14], data[15]]) as usize;
                let entry_bytes = num_entries.checked_mul(ENTRY_V2_SIZE)?;
                let influence_table_offset = HEADER_V2_SIZE.checked_add(entry_bytes)?;
                let influence_bytes = num_influences.checked_mul(INFLUENCE_V2_SIZE)?;
                let string_table_offset = influence_table_offset.checked_add(influence_bytes)?;
                if data.len() < string_table_offset {
                    return None;
                }
                Some(Self {
                    data,
                    version,
                    header_size: HEADER_V2_SIZE,
                    entry_size: ENTRY_V2_SIZE,
                    num_entries,
                    influence_table_offset,
                    num_influences,
                    string_table_offset,
                })
            }
            _ => None,
        }
    }

    /// Returns the RATT format version (`1` or `2`).
    #[inline]
    #[must_use]
    pub const fn version(&self) -> u16 {
        self.version
    }

    /// Number of asset records in the dictionary.
    #[inline]
    #[must_use]
    pub const fn len(&self) -> usize {
        self.num_entries
    }

    /// Whether the dictionary contains zero asset records.
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.num_entries == 0
    }

    /// Number of TracIn influence entries in the dictionary (`0` for v1).
    #[inline]
    #[must_use]
    pub const fn influence_len(&self) -> usize {
        self.num_influences
    }

    /// Retrieves an asset entry by 0-based index.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<RattEntryRef<'a>> {
        if index >= self.num_entries {
            return None;
        }
        let offset = self.header_size + index * self.entry_size;
        let entry_slice = &self.data[offset..offset + self.entry_size];
        let sha_prefix: &'a [u8; 16] = entry_slice[0..16].try_into().ok()?;
        let license_tier = entry_slice[16];
        let flags = entry_slice[17];

        let creator = self.read_str_pair(&entry_slice[18..24])?;
        let license = self.read_str_pair(&entry_slice[24..30])?;
        let category = self.read_str_pair(&entry_slice[30..36])?;

        if self.version == RATT_V1_VERSION {
            return Some(RattEntryRef {
                sha_prefix,
                license_tier,
                intent: SubmissionIntent::Grant,
                submitter_credit_opt_in: false,
                creator,
                license,
                category,
                host_uploader: None,
                submitter: None,
                source_url: None,
            });
        }

        let opt_in = (flags & FLAG_SUBMITTER_OPT_IN) != 0;
        let host_uploader = self.read_opt_str_pair(&entry_slice[36..42])?;
        let submitter = if opt_in {
            self.read_opt_str_pair(&entry_slice[42..48])?
        } else {
            None
        };
        let source_url = self.read_opt_str_pair(&entry_slice[48..54])?;

        Some(RattEntryRef {
            sha_prefix,
            license_tier,
            intent: decode_intent(flags),
            submitter_credit_opt_in: opt_in,
            creator,
            license,
            category,
            host_uploader,
            submitter,
            source_url,
        })
    }

    /// Retrieves a TracIn influence entry by 0-based index.
    #[must_use]
    pub fn influence_get(&self, index: usize) -> Option<RattInfluenceRef<'a>> {
        if index >= self.num_influences {
            return None;
        }
        let offset = self.influence_table_offset + index * INFLUENCE_V2_SIZE;
        let slice = &self.data[offset..offset + INFLUENCE_V2_SIZE];
        let entry_index = u32::from_le_bytes(slice[0..4].try_into().ok()?);
        if (entry_index as usize) >= self.num_entries {
            return None;
        }
        let probe_label = self.read_str_pair(&slice[4..10])?;
        let checkpoint_count = u16::from_le_bytes(slice[10..12].try_into().ok()?);
        let score = f32::from_le_bytes(slice[12..16].try_into().ok()?);
        Some(RattInfluenceRef {
            entry_index,
            probe_label,
            score,
            checkpoint_count,
        })
    }

    /// Iterates over all TracIn influence entries matching `probe_label`.
    pub fn influence_for_probe(
        &self,
        probe_label: &'a str,
    ) -> impl Iterator<Item = RattInfluenceRef<'a>> + '_ {
        (0..self.num_influences)
            .filter_map(|i| self.influence_get(i))
            .filter(move |inf| inf.probe_label == probe_label)
    }

    #[inline]
    fn read_str_pair(&self, pair: &[u8]) -> Option<&'a str> {
        let off = u32::from_le_bytes(pair[0..4].try_into().ok()?) as usize;
        let len = u16::from_le_bytes(pair[4..6].try_into().ok()?) as usize;
        self.read_string(off, len)
    }

    #[inline]
    fn read_opt_str_pair(&self, pair: &[u8]) -> Option<Option<&'a str>> {
        let len = u16::from_le_bytes(pair[4..6].try_into().ok()?) as usize;
        if len == 0 {
            return Some(None);
        }
        let off = u32::from_le_bytes(pair[0..4].try_into().ok()?) as usize;
        self.read_string(off, len).map(Some)
    }

    #[inline]
    fn read_string(&self, offset: usize, len: usize) -> Option<&'a str> {
        let start = self.string_table_offset.checked_add(offset)?;
        let end = start.checked_add(len)?;
        if end > self.data.len() {
            return None;
        }
        std::str::from_utf8(&self.data[start..end]).ok()
    }

    /// Performs an O(log N) binary search for an asset matching a 16-byte SHA-256 prefix.
    #[must_use]
    pub fn lookup_by_prefix(&self, target_prefix: &[u8; 16]) -> Option<RattEntryRef<'a>> {
        let mut low = 0usize;
        let mut high = self.num_entries;
        while low < high {
            let mid = low + (high - low) / 2;
            let offset = self.header_size + mid * self.entry_size;
            let prefix: &[u8; 16] = (&self.data[offset..offset + 16]).try_into().ok()?;
            match prefix.cmp(target_prefix) {
                std::cmp::Ordering::Less => low = mid + 1,
                std::cmp::Ordering::Greater => high = mid,
                std::cmp::Ordering::Equal => return self.get(mid),
            }
        }
        None
    }

    /// Looks up a record by full or 32+-char hexadecimal SHA-256 prefix.
    #[must_use]
    pub fn lookup_by_hex(&self, hex_str: &str) -> Option<RattEntryRef<'a>> {
        let prefix = parse_hex_prefix_16(hex_str)?;
        self.lookup_by_prefix(&prefix)
    }

    /// Returns an iterator yielding all entries in index order.
    #[must_use]
    pub const fn iter(&self) -> RattIter<'a> {
        RattIter {
            dict: *self,
            current: 0,
        }
    }
}

/// Iterator over entries in [`RattDictionary`].
#[derive(Debug, Clone, Copy)]
pub struct RattIter<'a> {
    dict: RattDictionary<'a>,
    current: usize,
}

impl<'a> Iterator for RattIter<'a> {
    type Item = RattEntryRef<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.current < self.dict.len() {
            let item = self.dict.get(self.current);
            self.current += 1;
            item
        } else {
            None
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let rem = self.dict.len().saturating_sub(self.current);
        (rem, Some(rem))
    }
}

impl<'a> ExactSizeIterator for RattIter<'a> {}

struct StringInterner {
    buf: Vec<u8>,
    index: HashMap<String, (u32, u16)>,
}

impl StringInterner {
    fn new() -> Self {
        Self {
            buf: Vec::new(),
            index: HashMap::new(),
        }
    }

    fn intern(&mut self, s: &str) -> (u32, u16) {
        if s.is_empty() {
            return (0, 0);
        }
        if let Some(&pair) = self.index.get(s) {
            return pair;
        }
        let max_len = s.len().min(u16::MAX as usize);
        let mut cut = max_len;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        let slice = &s[..cut];
        let off = self.buf.len() as u32;
        let len = slice.len() as u16;
        self.buf.extend_from_slice(slice.as_bytes());
        self.index.insert(slice.to_string(), (off, len));
        (off, len)
    }

    fn intern_opt(&mut self, opt: Option<&str>) -> (u32, u16) {
        match opt.map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => self.intern(s),
            None => (0, 0),
        }
    }
}

/// Compiles asset attribution records and optional TracIn influence weights into RATT v2 bytes.
///
/// Influence rows whose `sha256_hex` does not match any record in `records` (for example,
/// tombstoned items excluded before compilation) are automatically omitted.
#[must_use]
pub fn compile_ratt_v2(
    mut records: Vec<RattRecordInput>,
    influences: Vec<RattInfluenceInput>,
) -> Vec<u8> {
    records.sort_by(|a, b| {
        decode_hex_prefix_16(&a.sha256_hex).cmp(&decode_hex_prefix_16(&b.sha256_hex))
    });

    let mut strings = StringInterner::new();
    let mut prefix_to_index: HashMap<[u8; 16], u32> = HashMap::with_capacity(records.len());

    struct PackedEntry {
        sha_prefix: [u8; 16],
        license_tier: u8,
        flags: u8,
        creator: (u32, u16),
        license: (u32, u16),
        category: (u32, u16),
        host_uploader: (u32, u16),
        submitter: (u32, u16),
        source_url: (u32, u16),
    }

    let mut packed_entries = Vec::with_capacity(records.len());
    for (idx, rec) in records.iter().enumerate() {
        let sha_prefix = decode_hex_prefix_16(&rec.sha256_hex);
        prefix_to_index.insert(sha_prefix, idx as u32);
        let mut flags = (encode_intent(rec.intent) << FLAG_INTENT_SHIFT) & FLAG_INTENT_MASK;
        if rec.submitter_credit_opt_in {
            flags |= FLAG_SUBMITTER_OPT_IN;
        }
        let submitter_str = if rec.submitter_credit_opt_in {
            rec.submitter.as_deref()
        } else {
            None
        };
        packed_entries.push(PackedEntry {
            sha_prefix,
            license_tier: rec.license_tier,
            flags,
            creator: strings.intern(&rec.creator),
            license: strings.intern(&rec.license),
            category: strings.intern(&rec.category),
            host_uploader: strings.intern_opt(rec.host_uploader.as_deref()),
            submitter: strings.intern_opt(submitter_str),
            source_url: strings.intern_opt(rec.source_url.as_deref()),
        });
    }

    struct PackedInfluence {
        entry_index: u32,
        probe_label: String,
        probe_pair: (u32, u16),
        checkpoint_count: u16,
        score: f32,
    }

    let mut packed_influences = Vec::new();
    for inf in influences {
        let Some(prefix) = parse_hex_prefix_16(&inf.sha256_hex) else {
            continue;
        };
        let Some(&entry_index) = prefix_to_index.get(&prefix) else {
            continue;
        };
        let probe_pair = strings.intern(&inf.probe_label);
        packed_influences.push(PackedInfluence {
            entry_index,
            probe_label: inf.probe_label,
            probe_pair,
            checkpoint_count: inf.checkpoint_count,
            score: if inf.score.is_finite() {
                inf.score
            } else {
                0.0
            },
        });
    }

    packed_influences.sort_by(|a, b| {
        a.probe_label
            .cmp(&b.probe_label)
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| a.entry_index.cmp(&b.entry_index))
    });

    let total_size = HEADER_V2_SIZE
        + packed_entries.len() * ENTRY_V2_SIZE
        + packed_influences.len() * INFLUENCE_V2_SIZE
        + strings.buf.len();
    let mut out = Vec::with_capacity(total_size);

    out.extend_from_slice(DICTIONARY_MAGIC);
    out.extend_from_slice(&RATT_V2_VERSION.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(packed_entries.len() as u32).to_le_bytes());
    out.extend_from_slice(&(packed_influences.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    for e in packed_entries {
        out.extend_from_slice(&e.sha_prefix);
        out.push(e.license_tier);
        out.push(e.flags);
        for (off, len) in [
            e.creator,
            e.license,
            e.category,
            e.host_uploader,
            e.submitter,
            e.source_url,
        ] {
            out.extend_from_slice(&off.to_le_bytes());
            out.extend_from_slice(&len.to_le_bytes());
        }
    }

    for inf in packed_influences {
        out.extend_from_slice(&inf.entry_index.to_le_bytes());
        out.extend_from_slice(&inf.probe_pair.0.to_le_bytes());
        out.extend_from_slice(&inf.probe_pair.1.to_le_bytes());
        out.extend_from_slice(&inf.checkpoint_count.to_le_bytes());
        out.extend_from_slice(&inf.score.to_le_bytes());
    }

    out.extend_from_slice(&strings.buf);
    out
}

/// Compiles a RATT v2 binary dictionary directly from an append-only ledger stream,
/// automatically excluding tombstoned and `ShowOnly` records.
pub fn compile_ratt_v2_from_ledger(
    entries: &[LedgerEntry],
    influences: Vec<RattInfluenceInput>,
    tier_fn: impl Fn(&LedgerRecord) -> u8,
) -> Vec<u8> {
    let records = active_records(entries)
        .into_iter()
        .filter(|r| r.intent != SubmissionIntent::ShowOnly)
        .map(|r| RattRecordInput {
            sha256_hex: r.sha256.clone(),
            creator: r.author.clone(),
            license: r.license_spdx.clone(),
            license_tier: tier_fn(r),
            category: r.surface.clone().unwrap_or_default(),
            host_uploader: r.host_uploader.clone(),
            submitter: r.submitter.as_ref().map(|s| s.name.clone()),
            submitter_credit_opt_in: r.submitter.as_ref().is_some_and(|s| s.credit_opt_in),
            source_url: r.source_url.clone(),
            intent: r.intent,
        })
        .collect();
    compile_ratt_v2(records, influences)
}

fn parse_hex_prefix_16(hex: &str) -> Option<[u8; 16]> {
    let clean = hex.trim();
    if clean.len() < 32 {
        return None;
    }
    let mut prefix = [0u8; 16];
    let bytes = clean.as_bytes();
    let (chunks, _) = bytes[..32].as_chunks::<2>();
    for (i, chunk) in chunks.iter().enumerate() {
        let byte_str = std::str::from_utf8(chunk).ok()?;
        prefix[i] = u8::from_str_radix(byte_str, 16).ok()?;
    }
    Some(prefix)
}

fn decode_hex_prefix_16(hex: &str) -> [u8; 16] {
    parse_hex_prefix_16(hex).unwrap_or([0u8; 16])
}
