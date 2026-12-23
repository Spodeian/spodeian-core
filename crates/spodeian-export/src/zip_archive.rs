//! Pure-Rust bounded PKZIP (`STORE` + `Deflate`) codec safe on `wasm32` and immune to
//! compression bombs and directory traversal (`../evil`).

use crate::{ArchiveUnpackLimits, ExportError};

const LOCAL_MAGIC: u32 = 0x0403_4b50;
const CD_MAGIC: u32 = 0x0201_4b50;
const EOCD_MAGIC: u32 = 0x0605_4b50;

fn validate_entry_path(name: &str) -> Result<(), ExportError> {
    if name.is_empty()
        || name.starts_with('/')
        || name.contains('\\')
        || name.contains(':')
        || name.bytes().any(|b| b == 0 || b < 0x20)
    {
        return Err(ExportError::UnsafeArchivePath(name.to_string()));
    }
    for segment in name.split('/') {
        if segment == ".." {
            return Err(ExportError::UnsafeArchivePath(name.to_string()));
        }
    }
    Ok(())
}

/// Packs `(entry_name, raw_bytes)` pairs into a standard PKZIP archive (`Deflate` or `STORE`).
pub fn pack_zip_entries(
    entries: &[(&str, &[u8])],
    compress_deflate: bool,
) -> Result<Vec<u8>, ExportError> {
    struct Prepared<'a> {
        name_bytes: &'a [u8],
        name_len: u16,
        crc: u32,
        uncomp_len: u32,
        method: u16,
        payload: Vec<u8>,
        comp_len: u32,
    }

    let prepared = spodeian_parallel::par_map_min(entries, 4, |&(name, raw)| {
        validate_entry_path(name)?;
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len())
            .map_err(|_| ExportError::InvalidArchive("entry name exceeds u16::MAX".into()))?;
        let crc = crc32fast::hash(raw);
        let uncomp_len = u32::try_from(raw.len())
            .map_err(|_| ExportError::InvalidArchive("entry exceeds 4 GiB ZIP limit".into()))?;
        let (method, payload): (u16, Vec<u8>) = if compress_deflate {
            let deflated = miniz_oxide::deflate::compress_to_vec(raw, 6);
            if deflated.len() < raw.len() {
                (8, deflated)
            } else {
                (0, raw.to_vec())
            }
        } else {
            (0, raw.to_vec())
        };
        let comp_len = u32::try_from(payload.len()).map_err(|_| {
            ExportError::InvalidArchive("compressed payload exceeds u32::MAX".into())
        })?;
        Ok::<Prepared<'_>, ExportError>(Prepared {
            name_bytes,
            name_len,
            crc,
            uncomp_len,
            method,
            payload,
            comp_len,
        })
    });

    let mut out = Vec::new();
    let mut cd = Vec::new();

    for item in prepared {
        let Prepared {
            name_bytes,
            name_len,
            crc,
            uncomp_len,
            method,
            payload,
            comp_len,
        } = item?;
        let local_offset = u32::try_from(out.len())
            .map_err(|_| ExportError::InvalidArchive("archive offset exceeds u32::MAX".into()))?;

        // Local file header (30B)
        out.extend_from_slice(&LOCAL_MAGIC.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x5421u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_len.to_le_bytes());
        out.extend_from_slice(&uncomp_len.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&payload);

        // Central Directory header (46B)
        cd.extend_from_slice(&CD_MAGIC.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0x0800u16.to_le_bytes());
        cd.extend_from_slice(&method.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0x5421u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&comp_len.to_le_bytes());
        cd.extend_from_slice(&uncomp_len.to_le_bytes());
        cd.extend_from_slice(&name_len.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes()); // extra
        cd.extend_from_slice(&0u16.to_le_bytes()); // comment
        cd.extend_from_slice(&0u16.to_le_bytes()); // disk
        cd.extend_from_slice(&0u16.to_le_bytes()); // internal attr
        cd.extend_from_slice(&0u32.to_le_bytes()); // external attr
        cd.extend_from_slice(&local_offset.to_le_bytes());
        cd.extend_from_slice(name_bytes);
    }

    let cd_offset = u32::try_from(out.len())
        .map_err(|_| ExportError::InvalidArchive("CD offset exceeds u32::MAX".into()))?;
    let cd_size = u32::try_from(cd.len())
        .map_err(|_| ExportError::InvalidArchive("CD size exceeds u32::MAX".into()))?;
    let count = u16::try_from(entries.len())
        .map_err(|_| ExportError::InvalidArchive("entry count exceeds u16::MAX".into()))?;

    out.extend_from_slice(&cd);
    out.extend_from_slice(&EOCD_MAGIC.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

fn read_u16(b: &[u8], off: usize) -> Result<u16, ExportError> {
    let slice = b
        .get(off..off + 2)
        .ok_or_else(|| ExportError::InvalidArchive("unexpected EOF reading u16".into()))?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(b: &[u8], off: usize) -> Result<u32, ExportError> {
    let slice = b
        .get(off..off + 4)
        .ok_or_else(|| ExportError::InvalidArchive("unexpected EOF reading u32".into()))?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// Unpacks a PKZIP archive under [`ArchiveUnpackLimits`], validating paths, entry bounds,
/// inflation limits, compression ratio, total unpacked size, and CRC-32 checksums.
pub fn unpack_zip_bounded(
    zip_bytes: &[u8],
    limits: &ArchiveUnpackLimits,
) -> Result<Vec<(String, Vec<u8>)>, ExportError> {
    if zip_bytes.len() < 22 {
        return Err(ExportError::InvalidArchive(
            "archive shorter than EOCD".into(),
        ));
    }
    let min_start = zip_bytes.len().saturating_sub(22 + 65_535);
    let mut eocd_pos = None;
    for pos in (min_start..=zip_bytes.len() - 22).rev() {
        if read_u32(zip_bytes, pos)? == EOCD_MAGIC {
            eocd_pos = Some(pos);
            break;
        }
    }
    let eocd = eocd_pos.ok_or_else(|| ExportError::InvalidArchive("missing ZIP EOCD".into()))?;
    let entries_total = usize::from(read_u16(zip_bytes, eocd + 10)?);
    let cd_size = read_u32(zip_bytes, eocd + 12)? as usize;
    let cd_offset = read_u32(zip_bytes, eocd + 16)? as usize;

    if entries_total > limits.max_entries {
        return Err(ExportError::DecompressionLimitExceeded(format!(
            "ZIP entry count {entries_total} exceeds limit {}",
            limits.max_entries
        )));
    }
    let cd_end = cd_offset
        .checked_add(cd_size)
        .ok_or_else(|| ExportError::InvalidArchive("CD range overflow".into()))?;
    if cd_end > eocd {
        return Err(ExportError::InvalidArchive("CD extends past EOCD".into()));
    }

    let mut results = Vec::with_capacity(entries_total);
    let mut cursor = cd_offset;
    let mut total_unpacked = 0u64;

    for _ in 0..entries_total {
        if cursor + 46 > cd_end || read_u32(zip_bytes, cursor)? != CD_MAGIC {
            return Err(ExportError::InvalidArchive(
                "invalid central directory record".into(),
            ));
        }
        let method = read_u16(zip_bytes, cursor + 10)?;
        let expected_crc = read_u32(zip_bytes, cursor + 16)?;
        let comp_size = read_u32(zip_bytes, cursor + 20)? as usize;
        let decl_uncomp = u64::from(read_u32(zip_bytes, cursor + 24)?);
        let name_len = usize::from(read_u16(zip_bytes, cursor + 28)?);
        let extra_len = usize::from(read_u16(zip_bytes, cursor + 30)?);
        let comment_len = usize::from(read_u16(zip_bytes, cursor + 32)?);
        let local_off = read_u32(zip_bytes, cursor + 42)? as usize;

        let name_start = cursor + 46;
        let name_end = name_start + name_len;
        if name_end + extra_len + comment_len > cd_end {
            return Err(ExportError::InvalidArchive("truncated CD filename".into()));
        }
        let name = core::str::from_utf8(&zip_bytes[name_start..name_end])
            .map_err(|_| ExportError::InvalidArchive("non-UTF8 ZIP filename".into()))?
            .to_string();
        validate_entry_path(&name)?;

        if decl_uncomp > limits.max_entry_bytes
            || u64::try_from(comp_size).unwrap_or(u64::MAX) > limits.max_entry_bytes
        {
            return Err(ExportError::DecompressionLimitExceeded(format!(
                "ZIP entry `{name}` exceeds max_entry_bytes ({})",
                limits.max_entry_bytes
            )));
        }

        if local_off + 30 > zip_bytes.len() || read_u32(zip_bytes, local_off)? != LOCAL_MAGIC {
            return Err(ExportError::InvalidArchive(
                "invalid local file header".into(),
            ));
        }
        let l_name_len = usize::from(read_u16(zip_bytes, local_off + 26)?);
        let l_extra_len = usize::from(read_u16(zip_bytes, local_off + 28)?);
        let data_start = local_off + 30 + l_name_len + l_extra_len;
        let data_end = data_start
            .checked_add(comp_size)
            .ok_or_else(|| ExportError::InvalidArchive("local entry overflow".into()))?;
        if data_end > cd_offset {
            return Err(ExportError::InvalidArchive(
                "local entry data out of bounds".into(),
            ));
        }
        let comp_slice = &zip_bytes[data_start..data_end];

        let raw = match method {
            0 => comp_slice.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(
                comp_slice,
                limits.max_entry_bytes as usize,
            )
            .map_err(|e| {
                ExportError::DecompressionLimitExceeded(format!(
                    "Deflate limit/decode failed for `{name}`: {e:?}"
                ))
            })?,
            other => {
                return Err(ExportError::InvalidArchive(format!(
                    "unsupported ZIP compression method {other}"
                )));
            }
        };

        if raw.len() > 1024 {
            let ratio = (raw.len() as f64) / (comp_slice.len().max(1) as f64);
            if ratio > limits.max_compression_ratio {
                return Err(ExportError::DecompressionLimitExceeded(format!(
                    "entry `{name}` compression ratio {ratio:.1}x exceeds limit {:.1}x",
                    limits.max_compression_ratio
                )));
            }
        }

        total_unpacked = total_unpacked
            .checked_add(raw.len() as u64)
            .ok_or_else(|| {
                ExportError::DecompressionLimitExceeded("total ZIP size overflow".into())
            })?;
        if total_unpacked > limits.max_total_bytes {
            return Err(ExportError::DecompressionLimitExceeded(format!(
                "total unpacked ZIP size {total_unpacked} exceeds {}",
                limits.max_total_bytes
            )));
        }

        let actual_crc = crc32fast::hash(&raw);
        if actual_crc != expected_crc {
            return Err(ExportError::InvalidArchive(format!(
                "CRC-32 mismatch for ZIP entry `{name}`"
            )));
        }

        results.push((name, raw));
        cursor = name_end + extra_len + comment_len;
    }

    Ok(results)
}
