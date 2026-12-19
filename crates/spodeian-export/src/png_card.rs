//! Zero-reencode lossless PNG dimension verification and `tEXt`/`iTXt` card chunk codecs.

use crate::ExportError;
use base64::Engine as _;

const PNG_SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
type PngChunk<'a> = ([u8; 4], &'a [u8]);

fn parse_chunks(png_bytes: &[u8]) -> Result<Vec<PngChunk<'_>>, ExportError> {
    if png_bytes.len() < 8 || png_bytes[..8] != PNG_SIG {
        return Err(ExportError::InvalidPng("missing PNG signature".into()));
    }
    let mut chunks = Vec::new();
    let mut pos = 8usize;
    while pos + 12 <= png_bytes.len() {
        let len = u32::from_be_bytes([
            png_bytes[pos],
            png_bytes[pos + 1],
            png_bytes[pos + 2],
            png_bytes[pos + 3],
        ]) as usize;
        let kind: [u8; 4] = [
            png_bytes[pos + 4],
            png_bytes[pos + 5],
            png_bytes[pos + 6],
            png_bytes[pos + 7],
        ];
        let data_start = pos + 8;
        let data_end = data_start
            .checked_add(len)
            .ok_or_else(|| ExportError::InvalidPng("chunk length overflow".into()))?;
        let crc_end = data_end
            .checked_add(4)
            .ok_or_else(|| ExportError::InvalidPng("chunk CRC overflow".into()))?;
        if crc_end > png_bytes.len() {
            return Err(ExportError::InvalidPng("truncated PNG chunk".into()));
        }
        let data = &png_bytes[data_start..data_end];
        let expected_crc = u32::from_be_bytes([
            png_bytes[data_end],
            png_bytes[data_end + 1],
            png_bytes[data_end + 2],
            png_bytes[data_end + 3],
        ]);
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&kind);
        hasher.update(data);
        if hasher.finalize() != expected_crc {
            return Err(ExportError::InvalidPng(format!(
                "CRC mismatch in chunk {}",
                String::from_utf8_lossy(&kind)
            )));
        }
        chunks.push((kind, data));
        pos = crc_end;
        if &kind == b"IEND" {
            break;
        }
    }
    if chunks.first().is_none_or(|(k, _)| k != b"IHDR") {
        return Err(ExportError::InvalidPng("missing leading IHDR chunk".into()));
    }
    Ok(chunks)
}

fn push_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&kind);
    hasher.update(data);
    out.extend_from_slice(&hasher.finalize().to_be_bytes());
}

/// Reads PNG `(width, height)` directly from `IHDR` without decoding pixel data.
pub fn read_png_dimensions(png_bytes: &[u8]) -> Result<(u32, u32), ExportError> {
    let chunks = parse_chunks(png_bytes)?;
    let (_, ihdr) = chunks[0];
    if ihdr.len() < 8 {
        return Err(ExportError::InvalidPng("IHDR shorter than 8 bytes".into()));
    }
    let width = u32::from_be_bytes([ihdr[0], ihdr[1], ihdr[2], ihdr[3]]);
    let height = u32::from_be_bytes([ihdr[4], ihdr[5], ihdr[6], ihdr[7]]);
    Ok((width, height))
}

/// Verifies that `png_bytes` is valid and `width <= max_width && height <= max_height`.
pub fn verify_png_dimensions(
    png_bytes: &[u8],
    max_width: u32,
    max_height: u32,
) -> Result<(u32, u32), ExportError> {
    let (w, h) = read_png_dimensions(png_bytes)?;
    if w == 0 || h == 0 || w > max_width || h > max_height {
        return Err(ExportError::ImageDimensionsExceeded {
            width: w,
            height: h,
            max_width,
            max_height,
        });
    }
    Ok((w, h))
}

/// Extracts `(keyword, decoded_text)` pairs from `tEXt` and `iTXt` PNG chunks under byte caps.
pub fn extract_png_text_chunks(
    png_bytes: &[u8],
    max_text_bytes: usize,
) -> Result<Vec<(String, String)>, ExportError> {
    let chunks = parse_chunks(png_bytes)?;
    let mut out = Vec::new();
    for (kind, data) in chunks {
        if &kind == b"tEXt" {
            let Some(nul) = data.iter().position(|&b| b == 0) else {
                continue;
            };
            let kw = String::from_utf8_lossy(&data[..nul]).to_string();
            let raw = &data[nul + 1..];
            if raw.len() > max_text_bytes {
                return Err(ExportError::DecompressionLimitExceeded(format!(
                    "PNG tEXt chunk `{kw}` exceeds {max_text_bytes} bytes"
                )));
            }
            let text: String = raw.iter().map(|&b| char::from(b)).collect();
            out.push((kw, text));
        } else if &kind == b"iTXt" {
            let Some(nul1) = data.iter().position(|&b| b == 0) else {
                continue;
            };
            if data.len() < nul1 + 3 {
                continue;
            }
            let kw = String::from_utf8_lossy(&data[..nul1]).to_string();
            let comp_flag = data[nul1 + 1];
            let rest = &data[nul1 + 3..];
            // Skip language tag (NUL) + translated keyword (NUL)
            let Some(lang_nul) = rest.iter().position(|&b| b == 0) else {
                continue;
            };
            let after_lang = &rest[lang_nul + 1..];
            let Some(tr_nul) = after_lang.iter().position(|&b| b == 0) else {
                continue;
            };
            let payload = &after_lang[tr_nul + 1..];
            let decoded_bytes = if comp_flag == 1 {
                miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(payload, max_text_bytes)
                    .map_err(|e| {
                        ExportError::DecompressionLimitExceeded(format!(
                            "PNG iTXt `{kw}` inflate failed/exceeded limit: {e:?}"
                        ))
                    })?
            } else {
                if payload.len() > max_text_bytes {
                    return Err(ExportError::DecompressionLimitExceeded(format!(
                        "PNG iTXt `{kw}` exceeds {max_text_bytes} bytes"
                    )));
                }
                payload.to_vec()
            };
            let text = String::from_utf8(decoded_bytes)
                .map_err(|_| ExportError::InvalidPng(format!("non-UTF8 iTXt `{kw}`")))?;
            out.push((kw, text));
        }
    }
    Ok(out)
}

/// Losslessly embeds or replaces an uncompressed UTF-8 `iTXt` chunk named `keyword` right before `IEND`
/// without re-encoding `IDAT` image pixels.
pub fn embed_png_text_chunk(
    png_bytes: &[u8],
    keyword: &str,
    text: &str,
) -> Result<Vec<u8>, ExportError> {
    if keyword.is_empty() || keyword.len() > 79 || keyword.as_bytes().contains(&0) {
        return Err(ExportError::InvalidPng("invalid PNG chunk keyword".into()));
    }
    let chunks = parse_chunks(png_bytes)?;
    let mut out = Vec::with_capacity(png_bytes.len() + keyword.len() + text.len() + 32);
    out.extend_from_slice(&PNG_SIG);

    let mut new_data = Vec::with_capacity(keyword.len() + 5 + text.len());
    new_data.extend_from_slice(keyword.as_bytes());
    new_data.extend_from_slice(&[0u8, 0u8, 0u8, 0u8, 0u8]); // NUL + comp_flag=0 + method=0 + lang NUL + trans NUL
    new_data.extend_from_slice(text.as_bytes());

    let mut inserted = false;
    for (kind, data) in chunks {
        if (&kind == b"tEXt" || &kind == b"iTXt")
            && let Some(nul) = data.iter().position(|&b| b == 0)
            && &data[..nul] == keyword.as_bytes()
        {
            continue;
        }
        if &kind == b"IEND" && !inserted {
            push_chunk(&mut out, *b"iTXt", &new_data);
            inserted = true;
        }
        push_chunk(&mut out, kind, data);
    }
    if !inserted {
        push_chunk(&mut out, *b"iTXt", &new_data);
        push_chunk(&mut out, *b"IEND", &[]);
    }
    Ok(out)
}

/// Extracts base64-encoded Character Card JSON preferring `ccv3` over `chara`.
pub fn extract_chara_card_json(
    png_bytes: &[u8],
    max_json_bytes: usize,
) -> Result<Option<String>, ExportError> {
    let chunks = extract_png_text_chunks(png_bytes, max_json_bytes.saturating_mul(2))?;
    let selected = chunks
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("ccv3"))
        .or_else(|| chunks.iter().find(|(k, _)| k.eq_ignore_ascii_case("chara")));
    let Some((_, b64)) = selected else {
        return Ok(None);
    };
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| ExportError::InvalidPng(format!("invalid base64 card chunk: {e}")))?;
    if decoded.len() > max_json_bytes {
        return Err(ExportError::DecompressionLimitExceeded(format!(
            "decoded card JSON ({}) exceeds {max_json_bytes}",
            decoded.len()
        )));
    }
    let json = String::from_utf8(decoded)
        .map_err(|_| ExportError::InvalidPng("card JSON is not valid UTF-8".into()))?;
    Ok(Some(json))
}

/// Base64-encodes `card_json` and embeds it losslessly under `keyword` (`"ccv3"` or `"chara"`).
pub fn embed_chara_card_json(
    png_bytes: &[u8],
    keyword: &str,
    card_json: &str,
) -> Result<Vec<u8>, ExportError> {
    let b64 = base64::engine::general_purpose::STANDARD.encode(card_json.as_bytes());
    embed_png_text_chunk(png_bytes, keyword, &b64)
}
