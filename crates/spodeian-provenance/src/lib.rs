#![forbid(unsafe_code)]
#![deny(missing_docs)]
//! # Spodeian Provenance
//!
//! Whole-token & compound SPDX license verification, unified v2 `LedgerRecord` +
//! `AssetProvenanceRecord` schemas, host policy gates, rights-reservation checks,
//! append-only tombstones, deterministic `ATTRIBUTIONS.txt`, and zero-copy `RATT` v1/v2.

pub mod ratt;

pub use ratt::{
    BinaryAttributionDictionary, DICTIONARY_MAGIC, ENTRY_V1_SIZE, ENTRY_V2_SIZE, HEADER_V1_SIZE,
    HEADER_V2_SIZE, INFLUENCE_V2_SIZE, RATT_V1_VERSION, RATT_V2_VERSION, RattDictionary,
    RattEntryRef, RattInfluenceInput, RattInfluenceRef, RattIter, RattRecordInput, compile_ratt_v2,
    compile_ratt_v2_from_ledger,
};

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use thiserror::Error;

/// Errors raised while validating provenance records or license tokens.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProvenanceError {
    /// A required field is empty.
    #[error("missing required field `{0}` on record `{1}`")]
    MissingField(&'static str, String),
    /// The license is not allowed or not recognised.
    #[error("disallowed or unrecognized license `{license}` on record `{id}`")]
    DisallowedLicense {
        /// Id of the record.
        id: String,
        /// License it named.
        license: String,
    },
    /// Two records share an id.
    #[error("duplicate record id `{0}`")]
    DuplicateId(String),
    /// Two records share a SHA-256.
    #[error("duplicate sha256 digest `{0}`")]
    DuplicateSha256(String),
    /// A contributor grant has no rights warranty.
    #[error("contributor grant `{0}` missing explicit rights_warranty")]
    MissingRightsWarranty(String),
    /// A ledger line is not valid JSON for an entry.
    #[error("failed to parse ledger line {line}: {message}")]
    ParseError {
        /// Line number, from 1.
        line: usize,
        /// What the parser reported.
        message: String,
    },
}

/// Origin category for a curated or synthetic asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceOrigin {
    /// From Freesound.
    Freesound,
    /// Generated.
    Synthetic,
    /// Granted by a contributor.
    ContributorGrant,
    /// From a public-domain archive.
    PublicDomainArchive,
    /// From another, externally verified source.
    ExternalVerified,
    /// From Hugging Face.
    HuggingFace,
    /// From a role-playing game system reference document.
    RpgSrd,
}

/// Kind of external or generated asset tracked by provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    /// An audio asset.
    Audio,
    /// An image.
    Image,
    /// Model weights.
    ModelWeights,
    /// A character card.
    CharacterCard,
    /// A scene pack.
    ScenePack,
    /// A dataset.
    Dataset,
    /// A font.
    Font,
    /// A Rust crate.
    Crate,
    /// A WebAssembly plugin.
    PluginWasm,
}

/// Submitter attribution credit with explicit opt-in flag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmitterCredit {
    /// Name to credit.
    pub name: String,
    /// Whether the submitter asked to be credited.
    #[serde(default)]
    pub credit_opt_in: bool,
}

/// Submission intent declared at intake time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubmissionIntent {
    /// Uploader grants a license for training and distribution.
    #[default]
    Grant,
    /// Reference-only upload ("only showing"); never enters training or public credits.
    ShowOnly,
    /// Public URL suggestion whose eligibility derives from the source host's license.
    LinkSuggestion,
}

/// Cryptographic and timestamped evidence of a host's machine-readable licence response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenseEvidence {
    /// Host that answered.
    pub host: String,
    /// SHA-256 of its response.
    pub api_response_sha256: String,
    /// When it was fetched, as a Unix timestamp.
    pub retrieved_at_unix: u64,
    /// Address of the license it named.
    #[serde(default)]
    pub license_url: Option<String>,
}

/// Machine-readable TDM / generative-AI opt-out signals observed for a source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RightsReservations {
    /// `robots.txt` disallows it.
    #[serde(default)]
    pub robots_txt_disallowed: bool,
    /// A text-and-data-mining reservation is declared.
    #[serde(default)]
    pub tdm_reservation: bool,
    /// The host's terms reserve AI use.
    #[serde(default)]
    pub host_terms_reserve_ai: bool,
    /// The source's generative-AI preference; any non-blank value other than
    /// `no-additional-preferences` reserves.
    #[serde(default)]
    pub gen_ai_preference: Option<String>,
}

impl RightsReservations {
    /// Returns `true` when any reservation or opt-out blocks training eligibility.
    pub fn has_reservation(&self) -> bool {
        if self.robots_txt_disallowed || self.tdm_reservation || self.host_terms_reserve_ai {
            return true;
        }
        match self.gen_ai_preference.as_deref().map(str::trim) {
            Some(pref) if !pref.is_empty() => {
                !pref.eq_ignore_ascii_case("no-additional-preferences")
            }
            _ => false,
        }
    }
}

/// Reason an item was tombstoned in the append-only ledger.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TombstoneReason {
    /// The creator withdrew it.
    CreatorWithdrawal,
    /// A rights holder asked for removal.
    RightsTakedown,
    /// Removed for privacy.
    PrivacyErasure,
    /// Its license was withdrawn.
    LicenseRevoked,
    /// Rejected on quality.
    QualityRejected,
}

/// Append-only withdrawal or takedown marker referencing a ledger record `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerTombstone {
    /// Id of the record it withdraws.
    pub target_id: String,
    /// Why it was withdrawn.
    pub reason: TombstoneReason,
    /// When, as a Unix timestamp.
    pub recorded_at_unix: u64,
    /// Free-text note.
    #[serde(default)]
    pub note: Option<String>,
}

/// Unified provenance ledger record folding download, source, metadata, roles,
/// evidence, rights reservations, and tombstone fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LedgerRecord {
    /// Unique id.
    pub id: String,
    /// Title of the asset.
    pub title: String,
    /// Creator or rights holder.
    pub author: String,
    /// Where it came from, by category.
    pub origin: SourceOrigin,
    /// SPDX license identifier.
    pub license_spdx: String,
    /// Where it came from.
    pub source_url: Option<String>,
    /// SHA-256 of the asset, in hex.
    pub sha256: String,
    /// Length in seconds.
    pub duration_secs: f64,
    /// Sample rate in hertz.
    pub sample_rate_hz: u32,
    /// Surface or category label, such as `tin_roof`; becomes the RATT category.
    pub surface: Option<String>,
    /// Whether the provider warranted the rights.
    pub rights_warranty: bool,
    /// When it was added, as a Unix timestamp.
    pub ingested_at_unix: u64,
    /// Who uploaded it where it is hosted.
    #[serde(default)]
    pub host_uploader: Option<String>,
    /// Who submitted it.
    #[serde(default)]
    pub submitter: Option<SubmitterCredit>,
    /// What the submitter allows.
    #[serde(default)]
    pub intent: SubmissionIntent,
    /// Version of the agreement they accepted.
    #[serde(default)]
    pub agreement_version: Option<String>,
    /// Proof of the license the host reported.
    #[serde(default)]
    pub license_evidence: Option<LicenseEvidence>,
    /// Opt-out signals seen at the source.
    #[serde(default)]
    pub rights_reservations: RightsReservations,
    /// Inline withdrawal marker; separate tombstone entries do not set it (filter with
    /// `active_records`).
    #[serde(default)]
    pub tombstone: Option<LedgerTombstone>,
}

impl LedgerRecord {
    /// Returns `true` if this record carries an inline tombstone.
    #[inline]
    #[must_use]
    pub const fn is_tombstoned(&self) -> bool {
        self.tombstone.is_some()
    }

    /// Returns the primary creator / rights holder display name (`author`).
    #[inline]
    #[must_use]
    pub fn creator(&self) -> &str {
        &self.author
    }
}

/// Tagged append-only entry in `ledger.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "entry_type", rename_all = "snake_case")]
pub enum LedgerEntry {
    /// An asset.
    Record(Box<LedgerRecord>),
    /// A withdrawal of an asset.
    Tombstone(LedgerTombstone),
}

/// Parses an append-only JSONL ledger containing tagged v2 [`LedgerEntry`] lines
/// and/or legacy untagged v1 [`LedgerRecord`] lines.
pub fn parse_ledger_jsonl(src: &str) -> Result<Vec<LedgerEntry>, ProvenanceError> {
    let mut entries = Vec::new();
    for (idx, raw) in src.lines().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(entry) = serde_json::from_str::<LedgerEntry>(trimmed) {
            entries.push(entry);
            continue;
        }
        match serde_json::from_str::<LedgerRecord>(trimmed) {
            Ok(rec) => entries.push(LedgerEntry::Record(Box::new(rec))),
            Err(err) => {
                return Err(ProvenanceError::ParseError {
                    line: idx + 1,
                    message: err.to_string(),
                });
            }
        }
    }
    Ok(entries)
}

/// Returns all non-tombstoned records from an append-only ledger stream.
#[must_use]
pub fn active_records(entries: &[LedgerEntry]) -> Vec<&LedgerRecord> {
    let tombstoned_ids: HashSet<&str> = entries
        .iter()
        .filter_map(|e| match e {
            LedgerEntry::Tombstone(t) => Some(t.target_id.as_str()),
            LedgerEntry::Record(r) if r.is_tombstoned() => Some(r.id.as_str()),
            LedgerEntry::Record(_) => None,
        })
        .collect();

    entries
        .iter()
        .filter_map(|e| match e {
            LedgerEntry::Record(r)
                if !r.is_tombstoned() && !tombstoned_ids.contains(r.id.as_str()) =>
            {
                Some(r.as_ref())
            }
            _ => None,
        })
        .collect()
}

/// Per-host ingestion & commercial training policy verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostVerdict {
    /// Its content may be used.
    Allow,
    /// Usable only with a commercial agreement in place.
    Conditional,
    /// Held back.
    Quarantine,
    /// Not usable.
    Reject,
}

/// Policy rule for a single external source host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostPolicyEntry {
    /// Host the rule is for.
    pub host: String,
    /// What applies to it.
    pub verdict: HostVerdict,
    /// Whether a commercial agreement with the host is in place; matters for `Conditional`.
    #[serde(default)]
    pub commercial_agreement_active: bool,
    /// Free-text notes.
    #[serde(default)]
    pub notes: Option<String>,
}

/// Table of host-level policies evaluated fail-closed (unlisted hosts return [`HostVerdict::Reject`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostPolicyTable {
    /// One rule per host.
    #[serde(default)]
    pub entries: Vec<HostPolicyEntry>,
}

impl HostPolicyTable {
    /// Creates an empty host policy table (rejects all unlisted hosts).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Normalizes a hostname or URL to a lowercase bare host without scheme, port, or `www.`.
    #[must_use]
    pub fn normalize_host(raw: &str) -> String {
        let mut s = raw.trim().to_ascii_lowercase();
        if let Some((_, rest)) = s.split_once("://") {
            s = rest.to_string();
        }
        if let Some((host_port, _)) = s.split_once(['/', '?', '#']) {
            s = host_port.to_string();
        }
        if let Some((host, _)) = s.split_once(':') {
            s = host.to_string();
        }
        s.strip_prefix("www.").unwrap_or(&s).to_string()
    }

    /// Inserts or updates a host policy entry, normalizing its host key.
    pub fn upsert(&mut self, mut entry: HostPolicyEntry) {
        entry.host = Self::normalize_host(&entry.host);
        if let Some(existing) = self.entries.iter_mut().find(|e| e.host == entry.host) {
            *existing = entry;
        } else {
            self.entries.push(entry);
        }
    }

    fn find_entry(&self, host: &str) -> Option<&HostPolicyEntry> {
        let norm = Self::normalize_host(host);
        if norm.is_empty() {
            return None;
        }
        if let Some(exact) = self.entries.iter().find(|e| e.host == norm) {
            return Some(exact);
        }
        self.entries
            .iter()
            .filter(|e| norm.ends_with(&format!(".{}", e.host)))
            .max_by_key(|e| e.host.len())
    }

    /// Returns the policy verdict for `host` (or [`HostVerdict::Reject`] if unlisted).
    #[must_use]
    pub fn verdict_for(&self, host: &str) -> HostVerdict {
        self.find_entry(host)
            .map_or(HostVerdict::Reject, |e| e.verdict)
    }

    /// Returns `true` iff `host` is allowed for commercial model training.
    #[must_use]
    pub fn allows_commercial_training(&self, host: &str) -> bool {
        match self.find_entry(host) {
            Some(entry) => match entry.verdict {
                HostVerdict::Allow => true,
                HostVerdict::Conditional => entry.commercial_agreement_active,
                HostVerdict::Quarantine | HostVerdict::Reject => false,
            },
            None => false,
        }
    }
}

/// Reason a [`LedgerRecord`] is not eligible for commercial model training.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EligibilityDenial {
    /// The record carries an inline tombstone.
    Tombstoned,
    /// The submitter did not grant training.
    NonTrainingIntent(SubmissionIntent),
    /// A contributor grant has no rights warranty.
    MissingRightsWarranty,
    /// The license is not allowed.
    DisallowedLicense(String),
    /// The source reserves its rights.
    RightsReserved,
    /// The host's policy does not allow it.
    HostNotEligible {
        /// The host.
        host: String,
        /// Its verdict.
        verdict: HostVerdict,
    },
    /// A link suggestion has no license evidence, or a host policy applies and the record names no
    /// host.
    MissingHostEvidence,
}

/// Evaluates whether `record` is eligible for commercial model training under
/// license policy, intent, tombstones, rights reservations, and optional [`HostPolicyTable`].
pub fn commercial_training_eligible(
    record: &LedgerRecord,
    verifier: &LicenseVerifier,
    host_policies: Option<&HostPolicyTable>,
) -> Result<(), EligibilityDenial> {
    if record.is_tombstoned() {
        return Err(EligibilityDenial::Tombstoned);
    }
    if record.intent == SubmissionIntent::ShowOnly {
        return Err(EligibilityDenial::NonTrainingIntent(record.intent));
    }
    if record.rights_reservations.has_reservation() {
        return Err(EligibilityDenial::RightsReserved);
    }
    if record.origin == SourceOrigin::ContributorGrant && !record.rights_warranty {
        return Err(EligibilityDenial::MissingRightsWarranty);
    }
    if !verifier.is_allowed(&record.license_spdx) {
        return Err(EligibilityDenial::DisallowedLicense(
            record.license_spdx.clone(),
        ));
    }
    if record.intent == SubmissionIntent::LinkSuggestion && record.license_evidence.is_none() {
        return Err(EligibilityDenial::MissingHostEvidence);
    }

    if let Some(table) = host_policies {
        let host = record
            .license_evidence
            .as_ref()
            .map(|e| e.host.as_str())
            .or(record.source_url.as_deref())
            .map(HostPolicyTable::normalize_host)
            .filter(|h| !h.is_empty());

        if let Some(host_str) = host {
            if !matches!(record.origin, SourceOrigin::Synthetic)
                && !table.allows_commercial_training(&host_str)
            {
                return Err(EligibilityDenial::HostNotEligible {
                    verdict: table.verdict_for(&host_str),
                    host: host_str,
                });
            }
        } else if !matches!(
            record.origin,
            SourceOrigin::Synthetic | SourceOrigin::ContributorGrant
        ) {
            return Err(EligibilityDenial::MissingHostEvidence);
        }
    }

    Ok(())
}

/// Boolean helper around [`commercial_training_eligible`].
#[inline]
#[must_use]
pub fn is_commercial_training_eligible(
    record: &LedgerRecord,
    verifier: &LicenseVerifier,
    host_policies: Option<&HostPolicyTable>,
) -> bool {
    commercial_training_eligible(record, verifier, host_policies).is_ok()
}

/// Multi-modal provenance record for crates, open model weights, fonts, SRDs, cards, and media.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssetProvenanceRecord {
    /// Unique id.
    pub id: String,
    /// Title of the asset.
    pub title: String,
    /// Creator or rights holder.
    pub author: String,
    /// What sort of asset it is.
    pub kind: AssetKind,
    /// Where it came from, by category.
    pub origin: SourceOrigin,
    /// SPDX license identifier.
    pub license_spdx: String,
    /// Where it came from.
    pub source_url: Option<String>,
    /// SHA-256 of the asset, in hex.
    pub sha256: String,
    /// Adult-content flag; nothing in this crate reads it.
    pub allows_adult: bool,
    /// Whether the provider warranted the rights.
    pub rights_warranty: bool,
}

/// Policy-enforcing whole-token & compound-SPDX license verifier.
#[derive(Debug, Clone)]
pub struct LicenseVerifier {
    allowed_exact: HashSet<String>,
    forbidden_tokens: HashSet<String>,
}

impl Default for LicenseVerifier {
    fn default() -> Self {
        Self::commercial_safe_default()
    }
}

impl LicenseVerifier {
    /// Standard media/data D2/D4-compliant allowlist (`CC0`, Public Domain, `CC-BY 3.0/4.0`,
    /// Synthetic, Spodeian-D4) rejecting `NC`, `ND`, `SA`, and proprietary clauses.
    pub fn commercial_safe_default() -> Self {
        let allowed_exact = [
            "CC0-1.0",
            "CC0",
            "PD",
            "PUBLIC-DOMAIN",
            "CC-BY-3.0",
            "CC-BY-4.0",
            "SYNTHETIC",
            "SPODEIAN-D4",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();

        let forbidden_tokens = ["NC", "ND", "SA", "PROPRIETARY", "ALL-RIGHTS-RESERVED"]
            .into_iter()
            .map(str::to_string)
            .collect();

        Self {
            allowed_exact,
            forbidden_tokens,
        }
    }

    /// Commercial-safe allowlist for open-source code, model weights, fonts, and tabletop SRDs
    /// (adds permissive OSI/SPDX + `OFL-1.1` + `ORC`, while rejecting copyleft `GPL`/`AGPL` and `NC`/`ND`).
    #[must_use]
    pub fn software_and_weights_commercial_default() -> Self {
        let mut base = Self::commercial_safe_default();
        for lic in [
            "MIT",
            "APACHE-2.0",
            "BSD-2-CLAUSE",
            "BSD-3-CLAUSE",
            "0BSD",
            "ISC",
            "ZLIB",
            "BSL-1.0",
            "UNLICENSE",
            "UNICODE-3.0",
            "UNICODE-DFS-2016",
            "OFL-1.1",
            "UBUNTU-FONT-1.0",
            "ORC",
        ] {
            base.allowed_exact.insert(lic.to_string());
        }
        for bad in ["GPL", "AGPL", "SSPL", "RESEARCH"] {
            base.forbidden_tokens.insert(bad.to_string());
        }
        base
    }

    /// Extends this verifier with an additional exact uppercase license identifier.
    pub fn allow_exact(&mut self, license: &str) {
        self.allowed_exact.insert(Self::normalize(license));
    }

    /// Normalizes a license label into uppercase hyphen-separated canonical form,
    /// mapping standard Creative Commons URLs and canonical titles to SPDX IDs.
    #[must_use]
    pub fn normalize(raw: &str) -> String {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();

        if lower.contains("noncommercial")
            || lower.contains("non-commercial")
            || lower.contains("/by-nc")
            || lower.contains("noderivatives")
            || lower.contains("no-derivatives")
            || lower.contains("/by-nd")
            || lower.contains("sharealike")
            || lower.contains("share-alike")
            || lower.contains("/by-sa")
        {
            return trimmed.to_uppercase().replace([' ', '_'], "-");
        }

        if lower.contains("creativecommons.org/publicdomain/zero/1.0")
            || matches!(
                lower.as_str(),
                "cc0 1.0 universal" | "cc0-1.0-universal" | "cc0 universal"
            )
        {
            return "CC0-1.0".to_string();
        }
        if lower.contains("creativecommons.org/publicdomain/mark/")
            || lower.contains("creativecommons.org/licenses/publicdomain")
            || matches!(lower.as_str(), "pdm" | "pdm 1.0" | "pdm-1.0")
        {
            return "PUBLIC-DOMAIN".to_string();
        }
        if lower.contains("creativecommons.org/licenses/by/4.0")
            || matches!(
                lower.as_str(),
                "attribution 4.0" | "attribution 4.0 international" | "cc-by-4.0-international"
            )
        {
            return "CC-BY-4.0".to_string();
        }
        if lower.contains("creativecommons.org/licenses/by/3.0")
            || matches!(
                lower.as_str(),
                "attribution 3.0" | "attribution 3.0 unported" | "cc-by-3.0-unported"
            )
        {
            return "CC-BY-3.0".to_string();
        }

        trimmed.to_uppercase().replace([' ', '_'], "-")
    }

    fn normalize_preserving_ops(raw: &str) -> String {
        raw.trim().to_uppercase()
    }

    fn strip_outer_parens(mut s: &str) -> &str {
        loop {
            s = s.trim();
            if s.starts_with('(') && s.ends_with(')') {
                let inner = &s[1..s.len() - 1];
                let mut depth = 0i32;
                let mut balanced = true;
                for ch in inner.chars() {
                    match ch {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth < 0 {
                                balanced = false;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                if balanced && depth == 0 {
                    s = inner;
                    continue;
                }
            }
            return s;
        }
    }

    fn split_top_level<'a>(expr: &'a str, op: &str) -> Vec<&'a str> {
        let mut parts = Vec::new();
        let mut depth = 0i32;
        let mut start = 0usize;
        let bytes = expr.as_bytes();
        let op_bytes = op.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'(' => depth += 1,
                b')' => depth = (depth - 1).max(0),
                _ if depth == 0 && bytes[i..].starts_with(op_bytes) => {
                    parts.push(&expr[start..i]);
                    i += op_bytes.len();
                    start = i;
                    continue;
                }
                _ => {}
            }
            i += 1;
        }
        parts.push(&expr[start..]);
        parts
    }

    fn is_single_allowed(&self, term: &str) -> bool {
        let normalized = Self::normalize(Self::strip_outer_parens(term));
        if normalized.is_empty() {
            return false;
        }
        let tokens: Vec<&str> = normalized
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.iter().any(|t| self.forbidden_tokens.contains(*t)) {
            return false;
        }
        self.allowed_exact.contains(&normalized)
    }

    /// Checks whether `license` (single ID or compound SPDX `OR` / `AND` / `/` expression) is permitted.
    #[must_use]
    pub fn is_allowed(&self, license: &str) -> bool {
        let expr = Self::normalize_preserving_ops(license);
        let stripped = Self::strip_outer_parens(&expr);
        if stripped.is_empty() {
            return false;
        }
        let or_parts = Self::split_top_level(stripped, " OR ");
        if or_parts.len() > 1 {
            return or_parts.iter().any(|p| self.is_allowed(p));
        }
        let slash_parts = Self::split_top_level(stripped, " / ");
        if slash_parts.len() > 1 {
            return slash_parts.iter().any(|p| self.is_allowed(p));
        }
        let and_parts = Self::split_top_level(stripped, " AND ");
        if and_parts.len() > 1 {
            return and_parts.iter().all(|p| self.is_allowed(p));
        }
        self.is_single_allowed(stripped)
    }

    /// Returns `true` if the license requires human attribution (e.g. `CC-BY-*`, `MIT`, `APACHE-2.0`).
    #[must_use]
    pub fn requires_attribution(&self, license: &str) -> bool {
        let expr = Self::normalize_preserving_ops(license);
        let stripped = Self::strip_outer_parens(&expr);
        let or_parts = Self::split_top_level(stripped, " OR ");
        if or_parts.len() > 1 {
            return or_parts
                .iter()
                .filter(|p| self.is_allowed(p))
                .all(|p| self.requires_attribution(p));
        }
        let and_parts = Self::split_top_level(stripped, " AND ");
        if and_parts.len() > 1 {
            return and_parts.iter().any(|p| self.requires_attribution(p));
        }
        let norm = Self::normalize(stripped);
        !matches!(
            norm.as_str(),
            "CC0-1.0" | "CC0" | "PD" | "PUBLIC-DOMAIN" | "UNLICENSE" | "0BSD" | "SYNTHETIC" | ""
        )
    }
}

/// Validates a full ledger for required metadata, duplicate IDs/hashes, contributor warranties,
/// and license compliance.
pub fn validate_ledger(
    records: &[LedgerRecord],
    verifier: &LicenseVerifier,
) -> Result<(), ProvenanceError> {
    let mut seen_ids = HashSet::with_capacity(records.len());
    let mut seen_hashes = HashSet::with_capacity(records.len());

    for rec in records {
        if rec.id.trim().is_empty() {
            return Err(ProvenanceError::MissingField("id", rec.title.clone()));
        }
        if rec.title.trim().is_empty() {
            return Err(ProvenanceError::MissingField("title", rec.id.clone()));
        }
        if rec.sha256.trim().is_empty() {
            return Err(ProvenanceError::MissingField("sha256", rec.id.clone()));
        }
        if !seen_ids.insert(rec.id.clone()) {
            return Err(ProvenanceError::DuplicateId(rec.id.clone()));
        }
        if !seen_hashes.insert(rec.sha256.clone()) {
            return Err(ProvenanceError::DuplicateSha256(rec.sha256.clone()));
        }
        if rec.is_tombstoned() || rec.intent == SubmissionIntent::ShowOnly {
            continue;
        }
        if rec.origin == SourceOrigin::ContributorGrant && !rec.rights_warranty {
            return Err(ProvenanceError::MissingRightsWarranty(rec.id.clone()));
        }
        if !verifier.is_allowed(&rec.license_spdx) {
            return Err(ProvenanceError::DisallowedLicense {
                id: rec.id.clone(),
                license: rec.license_spdx.clone(),
            });
        }
    }
    Ok(())
}

/// Validates multi-modal model-weight, card, SRD, and media provenance records.
pub fn validate_asset_provenance(
    records: &[AssetProvenanceRecord],
    verifier: &LicenseVerifier,
) -> Result<(), ProvenanceError> {
    let mut seen_ids = HashSet::with_capacity(records.len());
    for rec in records {
        if rec.id.trim().is_empty() {
            return Err(ProvenanceError::MissingField("id", rec.title.clone()));
        }
        if rec.sha256.trim().is_empty() {
            return Err(ProvenanceError::MissingField("sha256", rec.id.clone()));
        }
        if !seen_ids.insert(rec.id.clone()) {
            return Err(ProvenanceError::DuplicateId(rec.id.clone()));
        }
        if rec.origin == SourceOrigin::ContributorGrant && !rec.rights_warranty {
            return Err(ProvenanceError::MissingRightsWarranty(rec.id.clone()));
        }
        if !verifier.is_allowed(&rec.license_spdx) {
            return Err(ProvenanceError::DisallowedLicense {
                id: rec.id.clone(),
                license: rec.license_spdx.clone(),
            });
        }
    }
    Ok(())
}

/// Renders deterministic `ATTRIBUTIONS.txt` sorted by `id` for all active non-`ShowOnly`
/// records requiring attribution (or all active non-`ShowOnly` records when `include_cc0` is `true`).
pub fn render_attributions_txt(
    records: &[LedgerRecord],
    verifier: &LicenseVerifier,
    include_cc0: bool,
) -> String {
    let mut sorted: Vec<&LedgerRecord> = records
        .iter()
        .filter(|r| !r.is_tombstoned() && r.intent != SubmissionIntent::ShowOnly)
        .filter(|r| include_cc0 || verifier.requires_attribution(&r.license_spdx))
        .collect();
    sorted.sort_by(|a, b| a.id.cmp(&b.id));

    let mut out = String::from("# Asset Attributions\n\n");
    if sorted.is_empty() {
        out.push_str("No attribution-required assets in this release.\n");
        return out;
    }
    for rec in sorted {
        let url = rec.source_url.as_deref().unwrap_or("local/internal");
        let uploader_note = rec
            .host_uploader
            .as_deref()
            .map(str::trim)
            .filter(|u| !u.is_empty() && *u != rec.author)
            .map(|u| format!(" (uploaded by {u})"))
            .unwrap_or_default();
        let submitter_note = rec
            .submitter
            .as_ref()
            .filter(|s| s.credit_opt_in && !s.name.trim().is_empty())
            .map(|s| format!(" (suggested by {})", s.name.trim()))
            .unwrap_or_default();
        out.push_str(&format!(
            "- [{}] \"{}\" by {}{}{} — {} ({})\n",
            rec.id, rec.title, rec.author, uploader_note, submitter_note, rec.license_spdx, url
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compound_spdx_and_model_weight_licenses() {
        let sw = LicenseVerifier::software_and_weights_commercial_default();
        assert!(sw.is_allowed("MIT OR Apache-2.0"));
        assert!(sw.is_allowed("(MIT OR GPL-3.0-only)"));
        assert!(sw.is_allowed("Apache-2.0"));
        assert!(sw.is_allowed("OFL-1.1"));
        assert!(sw.is_allowed("ORC"));
        assert!(!sw.is_allowed("Qwen-Research"));
        assert!(!sw.is_allowed("CC-BY-NC-4.0"));
        assert!(!sw.is_allowed("PolyForm-Noncommercial-1.0.0"));
        assert!(!sw.is_allowed("GPL-3.0-only"));
        assert!(!sw.requires_attribution("MIT OR CC0-1.0"));
        assert!(sw.requires_attribution("MIT OR Apache-2.0"));

        let weights = vec![AssetProvenanceRecord {
            id: "smollm2-360m-instruct-q4".to_string(),
            title: "SmolLM2-360M-Instruct".to_string(),
            author: "HuggingFaceTB".to_string(),
            kind: AssetKind::ModelWeights,
            origin: SourceOrigin::HuggingFace,
            license_spdx: "Apache-2.0".to_string(),
            source_url: Some("hf://HuggingFaceTB/SmolLM2-360M-Instruct".to_string()),
            sha256: "abc123".to_string(),
            allows_adult: true,
            rights_warranty: false,
        }];
        assert!(validate_asset_provenance(&weights, &sw).is_ok());
    }
}
