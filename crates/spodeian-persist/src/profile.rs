#![forbid(unsafe_code)]
//! Profile & receipt blob export/import with SHA-256 integrity checks, plus
//! browser `navigator.storage.persist()` and `estimate()` helpers.

use crate::StorageError;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

/// Current binary/JSON envelope schema version for exported profile bundles.
pub const PROFILE_BUNDLE_SCHEMA_VERSION: u32 = 1;
const BUNDLE_MAGIC: &[u8; 8] = b"SPODPROF";

/// Browser or host storage quota snapshot returned by [`estimate_storage_quota`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageQuotaInfo {
    /// Bytes in use.
    pub usage_bytes: u64,
    /// Bytes allowed.
    pub quota_bytes: u64,
    /// Whether the data is protected from eviction, when known.
    pub persisted: Option<bool>,
}

impl StorageQuotaInfo {
    /// Estimated remaining headroom in bytes.
    #[inline]
    #[must_use]
    pub const fn available_bytes(&self) -> u64 {
        self.quota_bytes.saturating_sub(self.usage_bytes)
    }

    /// Fraction of quota currently consumed in `[0.0, 1.0]`.
    #[inline]
    #[must_use]
    pub fn usage_ratio(&self) -> f64 {
        if self.quota_bytes == 0 {
            0.0
        } else {
            (self.usage_bytes as f64 / self.quota_bytes as f64).clamp(0.0, 1.0)
        }
    }
}

/// Receipt record bundled alongside user profiles (e.g. intake/withdrawal receipts).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReceiptRecord {
    /// Id of the receipt.
    pub id: String,
    /// What the receipt is for.
    pub kind: String,
    /// When it was made, as a Unix timestamp.
    pub created_at_unix: u64,
    /// Token that withdraws the submission, if there is one.
    #[serde(default)]
    pub withdrawal_token: Option<String>,
    /// The receipt's content, as JSON.
    pub payload_json: String,
}

/// Verified profile + receipts archive payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileBundle<T> {
    /// Version of the archive's shape.
    pub schema_version: u32,
    /// When it was exported, as a Unix timestamp.
    pub exported_at_unix: u64,
    /// The exported profile.
    pub profile: T,
    /// Receipts exported with it.
    #[serde(default)]
    pub receipts: Vec<ReceiptRecord>,
    /// SHA-256 over the archive's content, in hex.
    pub sha256: String,
}

#[derive(Serialize)]
struct ProfilePayload<'a, T> {
    schema_version: u32,
    exported_at_unix: u64,
    profile: &'a T,
    receipts: &'a [ReceiptRecord],
}

#[derive(Deserialize)]
struct OwnedPayload<T> {
    schema_version: u32,
    exported_at_unix: u64,
    profile: T,
    #[serde(default)]
    receipts: Vec<ReceiptRecord>,
}

#[derive(Serialize, Deserialize)]
struct WireEnvelope {
    schema_version: u32,
    sha256: String,
    payload_json: String,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Serializes `profile` and `receipts` into a checksummed, versioned portable blob.
pub fn export_profile_blob<T: Serialize>(
    profile: &T,
    receipts: &[ReceiptRecord],
    exported_at_unix: u64,
) -> Result<Vec<u8>, StorageError> {
    let payload = ProfilePayload {
        schema_version: PROFILE_BUNDLE_SCHEMA_VERSION,
        exported_at_unix,
        profile,
        receipts,
    };
    let payload_json = serde_json::to_string(&payload)
        .map_err(|e| StorageError::DeserializationFailed(e.to_string()))?;
    let sha256 = sha256_hex(payload_json.as_bytes());
    let env = WireEnvelope {
        schema_version: PROFILE_BUNDLE_SCHEMA_VERSION,
        sha256,
        payload_json,
    };
    let env_bytes =
        serde_json::to_vec(&env).map_err(|e| StorageError::DeserializationFailed(e.to_string()))?;
    let mut out = Vec::with_capacity(BUNDLE_MAGIC.len() + env_bytes.len());
    out.extend_from_slice(BUNDLE_MAGIC);
    out.extend_from_slice(&env_bytes);
    Ok(out)
}

/// Imports and verifies a profile bundle blob produced by [`export_profile_blob`].
pub fn import_profile_blob<T: DeserializeOwned>(
    bytes: &[u8],
) -> Result<ProfileBundle<T>, StorageError> {
    if bytes.is_empty() {
        return Err(StorageError::EmptyContent);
    }
    if bytes.len() < BUNDLE_MAGIC.len() || &bytes[..BUNDLE_MAGIC.len()] != BUNDLE_MAGIC {
        return Err(StorageError::DeserializationFailed(
            "invalid profile bundle magic header".to_string(),
        ));
    }
    let env: WireEnvelope = serde_json::from_slice(&bytes[BUNDLE_MAGIC.len()..])
        .map_err(|e| StorageError::DeserializationFailed(e.to_string()))?;
    if env.schema_version != PROFILE_BUNDLE_SCHEMA_VERSION {
        return Err(StorageError::DeserializationFailed(format!(
            "unsupported profile bundle schema version {}",
            env.schema_version
        )));
    }
    let actual_sha = sha256_hex(env.payload_json.as_bytes());
    if actual_sha != env.sha256 {
        return Err(StorageError::DeserializationFailed(
            "profile bundle SHA-256 integrity check failed".to_string(),
        ));
    }
    let owned: OwnedPayload<T> = serde_json::from_str(&env.payload_json)
        .map_err(|e| StorageError::DeserializationFailed(e.to_string()))?;
    Ok(ProfileBundle {
        schema_version: owned.schema_version,
        exported_at_unix: owned.exported_at_unix,
        profile: owned.profile,
        receipts: owned.receipts,
        sha256: actual_sha,
    })
}

/// Calls `navigator.storage.persist()` on `wasm32`, returning whether persistent storage
/// was granted (`None` if unavailable or on native targets).
pub async fn request_storage_persistence() -> Option<bool> {
    #[cfg(target_arch = "wasm32")]
    {
        spodeian_cache::web::request_persistent_storage().await.ok()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Some(true)
    }
}

/// Calls `navigator.storage.estimate()` and `persisted()` on `wasm32` (`None` on native).
pub async fn estimate_storage_quota() -> Option<StorageQuotaInfo> {
    #[cfg(target_arch = "wasm32")]
    {
        use spodeian_cache::web::{is_storage_persisted, storage_estimate};
        let estimate = storage_estimate().await.ok()?;
        Some(StorageQuotaInfo {
            // `as` saturates, and takes NaN and negatives to 0.
            usage_bytes: estimate.usage_bytes as u64,
            quota_bytes: estimate.quota_bytes as u64,
            persisted: is_storage_persisted().await.ok(),
        })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct TestProfile {
        preset: String,
        sleep_ceiling_lufs: f32,
        favorites: Vec<String>,
    }

    #[test]
    fn test_profile_and_receipts_blob_roundtrip_and_tamper_detection() {
        let profile = TestProfile {
            preset: "tin_roof_storm".to_string(),
            sleep_ceiling_lufs: -22.5,
            favorites: vec!["canopy".into(), "slate".into()],
        };
        let receipts = vec![ReceiptRecord {
            id: "sub_01".to_string(),
            kind: "contribution_grant".to_string(),
            created_at_unix: 1_700_000_123,
            withdrawal_token: Some("hmac-deadbeef".to_string()),
            payload_json: "{\"license\":\"CC-BY-4.0\"}".to_string(),
        }];

        let mut blob = export_profile_blob(&profile, &receipts, 1_700_000_500).unwrap();
        let restored: ProfileBundle<TestProfile> = import_profile_blob(&blob).unwrap();
        assert_eq!(restored.profile, profile);
        assert_eq!(restored.receipts, receipts);
        assert_eq!(restored.schema_version, PROFILE_BUNDLE_SCHEMA_VERSION);
        assert_eq!(restored.sha256.len(), 64);

        // Corrupt a payload byte -> integrity check must reject
        let last = blob.len() - 5;
        blob[last] ^= 0x20;
        assert!(import_profile_blob::<TestProfile>(&blob).is_err());
    }

    #[test]
    fn test_storage_quota_info_calculations() {
        let info = StorageQuotaInfo {
            usage_bytes: 250,
            quota_bytes: 1000,
            persisted: Some(true),
        };
        assert_eq!(info.available_bytes(), 750);
        assert!((info.usage_ratio() - 0.25).abs() < 1e-9);
    }
}
