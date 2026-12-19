//! Bounded streaming JSON Lines (`.jsonl`) export and import helpers.

use crate::ExportError;
use serde::{Serialize, de::DeserializeOwned};
use std::fmt::Write as _;

/// Serializes `items` into compact newline-delimited JSON (`.jsonl`).
pub fn export_to_jsonl<T: Serialize>(items: &[T]) -> Result<String, ExportError> {
    let mut out = String::new();
    for item in items {
        let line = serde_json::to_string(item)?;
        let _ = writeln!(&mut out, "{line}");
    }
    Ok(out)
}

/// Parses `.jsonl` records enforcing both per-line byte caps and total record limits.
pub fn import_from_jsonl_bounded<T: DeserializeOwned>(
    input: &str,
    max_line_bytes: usize,
    max_records: usize,
) -> Result<Vec<T>, ExportError> {
    let mut records = Vec::new();
    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.len() > max_line_bytes {
            return Err(ExportError::DecompressionLimitExceeded(format!(
                "JSONL line size {} exceeds limit {}",
                line.len(),
                max_line_bytes
            )));
        }
        if records.len() >= max_records {
            return Err(ExportError::DecompressionLimitExceeded(format!(
                "JSONL record count exceeds limit {max_records}"
            )));
        }
        records.push(serde_json::from_str::<T>(line)?);
    }
    Ok(records)
}
