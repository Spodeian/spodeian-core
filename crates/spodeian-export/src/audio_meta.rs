#![forbid(unsafe_code)]
//! Audio container metadata, contributor credits, machine-readable AI-content marking,
//! and C2PA JUMBF manifest envelopes across WAV (`RIFF INFO`, `iXML`, `JUMB`),
//! FLAC/Opus (Vorbis comments), and MP3 (`ID3v2.4`).

use crate::ExportError;
use serde::{Deserialize, Serialize};

/// IPTC `digitalSourceType` URI for generative AI audio (`trainedAlgorithmicMedia`).
pub const IPTC_TRAINED_ALGORITHMIC_MEDIA: &str =
    "http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia";

/// Machine-readable AI-generated content disclosure marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiContentMark {
    pub is_ai_generated: bool,
    pub generator_name: String,
    pub generator_version: String,
    pub digital_source_type: String,
    #[serde(default)]
    pub model_id: Option<String>,
}

impl Default for AiContentMark {
    fn default() -> Self {
        Self {
            is_ai_generated: true,
            generator_name: "Spodeian Audio Engine".to_string(),
            generator_version: "1.0".to_string(),
            digital_source_type: IPTC_TRAINED_ALGORITHMIC_MEDIA.to_string(),
            model_id: None,
        }
    }
}

/// Single contributor credit entry embedded in an exported audio file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioCreditEntry {
    pub creator: String,
    #[serde(default)]
    pub title: Option<String>,
    pub license: String,
    #[serde(default)]
    pub source_url: Option<String>,
    #[serde(default)]
    pub role: Option<String>,
}

/// Complete metadata, credits, AI-content mark, and optional C2PA signature payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AudioMetadata {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub comment: Option<String>,
    pub ai_mark: AiContentMark,
    #[serde(default)]
    pub credits: Vec<AudioCreditEntry>,
    #[serde(default)]
    pub c2pa_signature: Option<Vec<u8>>,
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn xml_unescape(s: &str) -> String {
    s.replace("&apos;", "'")
        .replace("&quot;", "\"")
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&amp;", "&")
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml_unescape(&xml[start..end]))
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn hex_decode(hex: &str) -> Option<Vec<u8>> {
    let clean = hex.trim();
    if !clean.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for pair in clean.as_bytes().as_chunks::<2>().0 {
        let s = std::str::from_utf8(pair).ok()?;
        out.push(u8::from_str_radix(s, 16).ok()?);
    }
    Some(out)
}

fn push_riff_chunk(out: &mut Vec<u8>, id: &[u8; 4], payload: &[u8]) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    if payload.len() % 2 == 1 {
        out.push(0);
    }
}

fn build_ixml_payload(meta: &AudioMetadata) -> Vec<u8> {
    let credits_json = serde_json::to_string(&meta.credits).unwrap_or_else(|_| "[]".to_string());
    let model_tag = meta
        .ai_mark
        .model_id
        .as_deref()
        .map(|m| format!("<MODEL_ID>{}</MODEL_ID>", xml_escape(m)))
        .unwrap_or_default();
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <BWFXML>\
         <IXML_VERSION>1.5</IXML_VERSION>\
         <AI_GENERATED>{}</AI_GENERATED>\
         <GENERATOR_NAME>{}</GENERATOR_NAME>\
         <GENERATOR_VERSION>{}</GENERATOR_VERSION>\
         <DIGITAL_SOURCE_TYPE>{}</DIGITAL_SOURCE_TYPE>\
         {model_tag}\
         <CREDITS_JSON>{}</CREDITS_JSON>\
         </BWFXML>",
        meta.ai_mark.is_ai_generated,
        xml_escape(&meta.ai_mark.generator_name),
        xml_escape(&meta.ai_mark.generator_version),
        xml_escape(&meta.ai_mark.digital_source_type),
        xml_escape(&credits_json),
    );
    xml.into_bytes()
}

fn build_riff_info_list(meta: &AudioMetadata) -> Vec<u8> {
    let mut sub = Vec::new();
    sub.extend_from_slice(b"INFO");
    let mut push_info = |tag: &[u8; 4], val: &str| {
        if !val.is_empty() {
            let mut bytes = val.as_bytes().to_vec();
            bytes.push(0);
            push_riff_chunk(&mut sub, tag, &bytes);
        }
    };
    if let Some(t) = &meta.title {
        push_info(b"INAM", t);
    }
    if let Some(a) = &meta.artist {
        push_info(b"IART", a);
    }
    let comment = meta.comment.clone().unwrap_or_else(|| {
        format!(
            "ai_generated={}; digitalSourceType={}",
            meta.ai_mark.is_ai_generated, meta.ai_mark.digital_source_type
        )
    });
    push_info(b"ICMT", &comment);
    push_info(
        b"ISFT",
        &format!(
            "{} {}",
            meta.ai_mark.generator_name, meta.ai_mark.generator_version
        ),
    );
    sub
}

fn bmff_box(box_type: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let size = (8 + payload.len()) as u32;
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(box_type);
    out.extend_from_slice(payload);
    out
}

/// Builds a C2PA JUMBF (`jumb` / `jumd` / `json` / optional `c2pa.signature`) manifest box.
#[must_use]
pub fn build_c2pa_jumbf_manifest(meta: &AudioMetadata) -> Vec<u8> {
    // Standard C2PA manifest store UUID: 63327061-0011-0010-8000-00aa00389b71
    const C2PA_UUID: [u8; 16] = [
        0x63, 0x32, 0x70, 0x61, 0x00, 0x11, 0x00, 0x10, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b,
        0x71,
    ];
    let mut jumd_payload = Vec::with_capacity(32);
    jumd_payload.extend_from_slice(&C2PA_UUID);
    jumd_payload.push(0x03); // requestable + label
    jumd_payload.extend_from_slice(b"c2pa\0");

    let assertion_json = serde_json::json!({
        "claim_generator": format!("{}/{}", meta.ai_mark.generator_name, meta.ai_mark.generator_version),
        "assertions": [
            {
                "label": "c2pa.actions",
                "data": {
                    "actions": [{
                        "action": "c2pa.created",
                        "digitalSourceType": meta.ai_mark.digital_source_type,
                    }]
                }
            },
            {
                "label": "spodeian.audio.credits",
                "data": {
                    "ai_generated": meta.ai_mark.is_ai_generated,
                    "model_id": meta.ai_mark.model_id,
                    "credits": meta.credits,
                }
            }
        ]
    });
    let json_bytes = serde_json::to_vec(&assertion_json).unwrap_or_default();

    let mut inner = Vec::new();
    inner.extend_from_slice(&bmff_box(b"jumd", &jumd_payload));
    inner.extend_from_slice(&bmff_box(b"json", &json_bytes));
    if let Some(sig) = &meta.c2pa_signature {
        inner.extend_from_slice(&bmff_box(b"c2sg", sig));
    }
    bmff_box(b"jumb", &inner)
}

/// Parses a C2PA JUMBF manifest box produced by [`build_c2pa_jumbf_manifest`].
pub fn parse_c2pa_jumbf_manifest(bytes: &[u8]) -> Option<AiContentMark> {
    if bytes.len() < 8 || &bytes[4..8] != b"jumb" {
        return None;
    }
    let mut pos = 8usize;
    while pos + 8 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[pos..pos + 4].try_into().ok()?) as usize;
        if len < 8 || pos + len > bytes.len() {
            return None;
        }
        let kind = &bytes[pos + 4..pos + 8];
        let payload = &bytes[pos + 8..pos + len];
        if kind == b"json" {
            let v: serde_json::Value = serde_json::from_slice(payload).ok()?;
            let gen_full = v.get("claim_generator")?.as_str()?;
            let (gen_name, gen_ver) = gen_full.split_once('/').unwrap_or((gen_full, "1.0"));
            let assertions = v.get("assertions")?.as_array()?;
            let digital_source_type = assertions
                .first()
                .and_then(|a| a.get("data"))
                .and_then(|d| d.get("actions"))
                .and_then(|a| a.as_array())
                .and_then(|arr| arr.first())
                .and_then(|x| x.get("digitalSourceType"))
                .and_then(|s| s.as_str())
                .unwrap_or(IPTC_TRAINED_ALGORITHMIC_MEDIA)
                .to_string();
            let credits_data = assertions.get(1).and_then(|a| a.get("data"));
            let is_ai_generated = credits_data
                .and_then(|d| d.get("ai_generated"))
                .and_then(|b| b.as_bool())
                .unwrap_or(true);
            let model_id = credits_data
                .and_then(|d| d.get("model_id"))
                .and_then(|m| m.as_str())
                .map(str::to_string);
            return Some(AiContentMark {
                is_ai_generated,
                generator_name: gen_name.to_string(),
                generator_version: gen_ver.to_string(),
                digital_source_type,
                model_id,
            });
        }
        pos += len;
    }
    None
}

/// Appends RIFF `LIST/INFO`, `iXML`, and C2PA `JUMB` metadata chunks to a WAV buffer.
pub fn embed_wav_metadata(wav_bytes: &[u8], meta: &AudioMetadata) -> Result<Vec<u8>, ExportError> {
    if wav_bytes.len() < 12 || &wav_bytes[0..4] != b"RIFF" || &wav_bytes[8..12] != b"WAVE" {
        return Err(ExportError::Audio("not a valid RIFF/WAVE buffer".into()));
    }
    let mut out = wav_bytes.to_vec();
    if out.len() % 2 == 1 {
        out.push(0);
    }
    let info_payload = build_riff_info_list(meta);
    push_riff_chunk(&mut out, b"LIST", &info_payload);
    let ixml_payload = build_ixml_payload(meta);
    push_riff_chunk(&mut out, b"iXML", &ixml_payload);
    let jumb = build_c2pa_jumbf_manifest(meta);
    push_riff_chunk(&mut out, b"JUMB", &jumb);

    let riff_size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&riff_size.to_le_bytes());
    Ok(out)
}

/// Extracts [`AudioMetadata`] from RIFF `LIST/INFO`, `iXML`, and `JUMB` chunks in a WAV buffer.
pub fn extract_wav_metadata(wav_bytes: &[u8]) -> Result<Option<AudioMetadata>, ExportError> {
    if wav_bytes.len() < 12 || &wav_bytes[0..4] != b"RIFF" || &wav_bytes[8..12] != b"WAVE" {
        return Err(ExportError::Audio("not a valid RIFF/WAVE buffer".into()));
    }
    let mut meta = AudioMetadata::default();
    let mut found = false;
    let mut offset = 12usize;
    while offset + 8 <= wav_bytes.len() {
        let id = &wav_bytes[offset..offset + 4];
        let size = u32::from_le_bytes([
            wav_bytes[offset + 4],
            wav_bytes[offset + 5],
            wav_bytes[offset + 6],
            wav_bytes[offset + 7],
        ]) as usize;
        let start = offset + 8;
        let Some(end) = start.checked_add(size) else {
            break;
        };
        if end > wav_bytes.len() {
            break;
        }
        let payload = &wav_bytes[start..end];
        if id == b"LIST" && payload.len() >= 4 && &payload[..4] == b"INFO" {
            let mut p = 4usize;
            while p + 8 <= payload.len() {
                let sub_id = &payload[p..p + 4];
                let sub_sz = u32::from_le_bytes([
                    payload[p + 4],
                    payload[p + 5],
                    payload[p + 6],
                    payload[p + 7],
                ]) as usize;
                let s_start = p + 8;
                let Some(s_end) = s_start.checked_add(sub_sz) else {
                    break;
                };
                if s_end > payload.len() {
                    break;
                }
                let text = std::str::from_utf8(&payload[s_start..s_end])
                    .unwrap_or("")
                    .trim_end_matches('\0')
                    .to_string();
                match sub_id {
                    b"INAM" => {
                        meta.title = Some(text);
                        found = true;
                    }
                    b"IART" => {
                        meta.artist = Some(text);
                        found = true;
                    }
                    b"ICMT" => {
                        meta.comment = Some(text);
                        found = true;
                    }
                    _ => {}
                }
                p = s_start + sub_sz + (sub_sz & 1);
            }
        } else if id == b"iXML"
            && let Ok(xml) = std::str::from_utf8(payload)
        {
            if let Some(ai) = extract_xml_tag(xml, "AI_GENERATED") {
                meta.ai_mark.is_ai_generated = ai == "true";
                found = true;
            }
            if let Some(g) = extract_xml_tag(xml, "GENERATOR_NAME") {
                meta.ai_mark.generator_name = g;
            }
            if let Some(v) = extract_xml_tag(xml, "GENERATOR_VERSION") {
                meta.ai_mark.generator_version = v;
            }
            if let Some(dst) = extract_xml_tag(xml, "DIGITAL_SOURCE_TYPE") {
                meta.ai_mark.digital_source_type = dst;
            }
            meta.ai_mark.model_id = extract_xml_tag(xml, "MODEL_ID");
            if let Some(cj) = extract_xml_tag(xml, "CREDITS_JSON")
                && let Ok(credits) = serde_json::from_str::<Vec<AudioCreditEntry>>(&cj)
            {
                meta.credits = credits;
            }
        } else if id == b"JUMB"
            && let Some(mark) = parse_c2pa_jumbf_manifest(payload)
        {
            meta.ai_mark = mark;
            found = true;
        }
        offset = start + size + (size & 1);
    }

    Ok(if found { Some(meta) } else { None })
}

/// Encodes [`AudioMetadata`] into a standard Vorbis comment block (for FLAC `VORBIS_COMMENT` or Opus `OpusTags`).
#[must_use]
pub fn encode_vorbis_comment_block(meta: &AudioMetadata) -> Vec<u8> {
    let mut fields: Vec<String> = Vec::new();
    if let Some(t) = &meta.title {
        fields.push(format!("TITLE={t}"));
    }
    if let Some(a) = &meta.artist {
        fields.push(format!("ARTIST={a}"));
    }
    if let Some(c) = &meta.comment {
        fields.push(format!("COMMENT={c}"));
    }
    fields.push(format!("AI_GENERATED={}", meta.ai_mark.is_ai_generated));
    fields.push(format!(
        "GENERATOR={} {}",
        meta.ai_mark.generator_name, meta.ai_mark.generator_version
    ));
    fields.push(format!(
        "DIGITAL_SOURCE_TYPE={}",
        meta.ai_mark.digital_source_type
    ));
    if let Some(m) = &meta.ai_mark.model_id {
        fields.push(format!("MODEL_ID={m}"));
    }
    if !meta.credits.is_empty()
        && let Ok(json) = serde_json::to_string(&meta.credits)
    {
        fields.push(format!("CREDITS_JSON={json}"));
    }
    let jumb = build_c2pa_jumbf_manifest(meta);
    fields.push(format!("C2PA_MANIFEST_HEX={}", hex_encode(&jumb)));

    let vendor = b"spodeian-export";
    let mut out = Vec::new();
    out.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    out.extend_from_slice(vendor);
    out.extend_from_slice(&(fields.len() as u32).to_le_bytes());
    for f in fields {
        let b = f.as_bytes();
        out.extend_from_slice(&(b.len() as u32).to_le_bytes());
        out.extend_from_slice(b);
    }
    out
}

/// Decodes a standard Vorbis comment block into [`AudioMetadata`].
pub fn decode_vorbis_comment_block(block: &[u8]) -> Result<AudioMetadata, ExportError> {
    if block.len() < 8 {
        return Err(ExportError::Audio("truncated Vorbis comment block".into()));
    }
    // A length word at `pos`, or the error that says which part was cut short.
    let word = |pos: usize, what: &str| -> Result<usize, ExportError> {
        block
            .get(pos..)
            .and_then(|b| b.first_chunk::<4>())
            .map(|w| u32::from_le_bytes(*w) as usize)
            .ok_or_else(|| ExportError::Audio(what.into()))
    };
    let vendor_len = word(0, "truncated Vorbis comment block")?;
    let mut pos = 4usize
        .checked_add(vendor_len)
        .ok_or_else(|| ExportError::Audio("Vorbis vendor length overflow".into()))?;
    let count = word(pos, "truncated Vorbis comment count")?;
    pos += 4;

    let mut meta = AudioMetadata::default();
    for _ in 0..count {
        let len = word(pos, "truncated Vorbis comment entry")?;
        pos += 4;
        if pos + len > block.len() {
            return Err(ExportError::Audio("truncated Vorbis comment string".into()));
        }
        let s = std::str::from_utf8(&block[pos..pos + len])
            .map_err(|_| ExportError::Audio("non-UTF8 Vorbis comment".into()))?;
        pos += len;
        if let Some((k, v)) = s.split_once('=') {
            match k.to_ascii_uppercase().as_str() {
                "TITLE" => meta.title = Some(v.to_string()),
                "ARTIST" => meta.artist = Some(v.to_string()),
                "COMMENT" => meta.comment = Some(v.to_string()),
                "AI_GENERATED" => meta.ai_mark.is_ai_generated = v == "true",
                "DIGITAL_SOURCE_TYPE" => meta.ai_mark.digital_source_type = v.to_string(),
                "MODEL_ID" => meta.ai_mark.model_id = Some(v.to_string()),
                "GENERATOR" => {
                    if let Some((name, ver)) = v.rsplit_once(' ') {
                        meta.ai_mark.generator_name = name.to_string();
                        meta.ai_mark.generator_version = ver.to_string();
                    } else {
                        meta.ai_mark.generator_name = v.to_string();
                    }
                }
                "CREDITS_JSON" => {
                    if let Ok(c) = serde_json::from_str::<Vec<AudioCreditEntry>>(v) {
                        meta.credits = c;
                    }
                }
                "C2PA_MANIFEST_HEX" => {
                    if let Some(jumb) = hex_decode(v)
                        && let Some(mark) = parse_c2pa_jumbf_manifest(&jumb)
                    {
                        meta.ai_mark = mark;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(meta)
}

const fn to_synchsafe(n: u32) -> [u8; 4] {
    [
        ((n >> 21) & 0x7F) as u8,
        ((n >> 14) & 0x7F) as u8,
        ((n >> 7) & 0x7F) as u8,
        (n & 0x7F) as u8,
    ]
}

fn from_synchsafe(b: [u8; 4]) -> u32 {
    (u32::from(b[0] & 0x7F) << 21)
        | (u32::from(b[1] & 0x7F) << 14)
        | (u32::from(b[2] & 0x7F) << 7)
        | u32::from(b[3] & 0x7F)
}

fn push_id3_text_frame(frames: &mut Vec<u8>, id: &[u8; 4], value: &str) {
    let mut body = Vec::with_capacity(1 + value.len());
    body.push(0x03); // UTF-8
    body.extend_from_slice(value.as_bytes());
    frames.extend_from_slice(id);
    frames.extend_from_slice(&to_synchsafe(body.len() as u32));
    frames.extend_from_slice(&[0, 0]);
    frames.extend_from_slice(&body);
}

fn push_id3_txxx_frame(frames: &mut Vec<u8>, desc: &str, value: &str) {
    let mut body = Vec::with_capacity(2 + desc.len() + value.len());
    body.push(0x03); // UTF-8
    body.extend_from_slice(desc.as_bytes());
    body.push(0);
    body.extend_from_slice(value.as_bytes());
    frames.extend_from_slice(b"TXXX");
    frames.extend_from_slice(&to_synchsafe(body.len() as u32));
    frames.extend_from_slice(&[0, 0]);
    frames.extend_from_slice(&body);
}

fn push_id3_priv_frame(frames: &mut Vec<u8>, owner: &str, data: &[u8]) {
    let mut body = Vec::with_capacity(1 + owner.len() + data.len());
    body.extend_from_slice(owner.as_bytes());
    body.push(0);
    body.extend_from_slice(data);
    frames.extend_from_slice(b"PRIV");
    frames.extend_from_slice(&to_synchsafe(body.len() as u32));
    frames.extend_from_slice(&[0, 0]);
    frames.extend_from_slice(&body);
}

/// Encodes an ID3v2.4 header + frames (`TIT2`, `TPE1`, `TXXX`, `PRIV` C2PA) ready to prepend to MP3 audio.
#[must_use]
pub fn encode_id3v24_tag(meta: &AudioMetadata) -> Vec<u8> {
    let mut frames = Vec::new();
    if let Some(t) = &meta.title {
        push_id3_text_frame(&mut frames, b"TIT2", t);
    }
    if let Some(a) = &meta.artist {
        push_id3_text_frame(&mut frames, b"TPE1", a);
    }
    if let Some(c) = &meta.comment {
        push_id3_txxx_frame(&mut frames, "COMMENT", c);
    }
    push_id3_txxx_frame(
        &mut frames,
        "AI_GENERATED",
        if meta.ai_mark.is_ai_generated {
            "true"
        } else {
            "false"
        },
    );
    push_id3_txxx_frame(
        &mut frames,
        "DIGITAL_SOURCE_TYPE",
        &meta.ai_mark.digital_source_type,
    );
    push_id3_txxx_frame(
        &mut frames,
        "GENERATOR",
        &format!(
            "{} {}",
            meta.ai_mark.generator_name, meta.ai_mark.generator_version
        ),
    );
    if let Some(m) = &meta.ai_mark.model_id {
        push_id3_txxx_frame(&mut frames, "MODEL_ID", m);
    }
    if !meta.credits.is_empty()
        && let Ok(json) = serde_json::to_string(&meta.credits)
    {
        push_id3_txxx_frame(&mut frames, "CREDITS_JSON", &json);
    }
    let jumb = build_c2pa_jumbf_manifest(meta);
    push_id3_priv_frame(&mut frames, "org.c2pa.manifest", &jumb);

    let mut out = Vec::with_capacity(10 + frames.len());
    out.extend_from_slice(b"ID3");
    out.extend_from_slice(&[4, 0, 0]); // ID3v2.4.0, no flags
    out.extend_from_slice(&to_synchsafe(frames.len() as u32));
    out.extend_from_slice(&frames);
    out
}

/// Decodes an ID3v2.4 tag prefix from an MP3 buffer into [`AudioMetadata`].
pub fn decode_id3v24_tag(bytes: &[u8]) -> Result<Option<AudioMetadata>, ExportError> {
    if bytes.len() < 10 || &bytes[0..3] != b"ID3" {
        return Ok(None);
    }
    let tag_size = from_synchsafe([bytes[6], bytes[7], bytes[8], bytes[9]]) as usize;
    let tag_end = (10 + tag_size).min(bytes.len());
    let mut pos = 10usize;
    let mut meta = AudioMetadata::default();

    while pos + 10 <= tag_end {
        let frame_id = &bytes[pos..pos + 4];
        if frame_id == [0, 0, 0, 0] {
            break;
        }
        let f_size = from_synchsafe([
            bytes[pos + 4],
            bytes[pos + 5],
            bytes[pos + 6],
            bytes[pos + 7],
        ]) as usize;
        let body_start = pos + 10;
        let Some(body_end) = body_start.checked_add(f_size) else {
            break;
        };
        if body_end > tag_end {
            break;
        }
        let body = &bytes[body_start..body_end];
        if frame_id == b"TIT2" && body.len() > 1 {
            meta.title = Some(String::from_utf8_lossy(&body[1..]).into_owned());
        } else if frame_id == b"TPE1" && body.len() > 1 {
            meta.artist = Some(String::from_utf8_lossy(&body[1..]).into_owned());
        } else if frame_id == b"TXXX" && body.len() > 1 {
            let rest = &body[1..];
            if let Some(sep) = rest.iter().position(|&b| b == 0) {
                let key = String::from_utf8_lossy(&rest[..sep]);
                let val = String::from_utf8_lossy(&rest[sep + 1..]);
                match key.as_ref() {
                    "COMMENT" => meta.comment = Some(val.into_owned()),
                    "AI_GENERATED" => meta.ai_mark.is_ai_generated = val == "true",
                    "DIGITAL_SOURCE_TYPE" => meta.ai_mark.digital_source_type = val.into_owned(),
                    "MODEL_ID" => meta.ai_mark.model_id = Some(val.into_owned()),
                    "GENERATOR" => {
                        if let Some((n, v)) = val.rsplit_once(' ') {
                            meta.ai_mark.generator_name = n.to_string();
                            meta.ai_mark.generator_version = v.to_string();
                        }
                    }
                    "CREDITS_JSON" => {
                        if let Ok(c) = serde_json::from_str::<Vec<AudioCreditEntry>>(&val) {
                            meta.credits = c;
                        }
                    }
                    _ => {}
                }
            }
        } else if frame_id == b"PRIV"
            && let Some(sep) = body.iter().position(|&b| b == 0)
        {
            let owner = &body[..sep];
            if owner == b"org.c2pa.manifest"
                && let Some(mark) = parse_c2pa_jumbf_manifest(&body[sep + 1..])
            {
                meta.ai_mark = mark;
            }
        }
        pos = body_end;
    }

    Ok(Some(meta))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export_to_wav_pcm32f;

    fn sample_meta() -> AudioMetadata {
        AudioMetadata {
            title: Some("Rain on Slate".to_string()),
            artist: Some("Spodeian Generator".to_string()),
            comment: Some("Synthetic procedural rain".to_string()),
            ai_mark: AiContentMark {
                is_ai_generated: true,
                generator_name: "Spodeian Audio".to_string(),
                generator_version: "3.0".to_string(),
                digital_source_type: IPTC_TRAINED_ALGORITHMIC_MEDIA.to_string(),
                model_id: Some("rainai-v3-eco".to_string()),
            },
            credits: vec![AudioCreditEntry {
                creator: "Alice Field".to_string(),
                title: Some("Tin Roof Drizzle".to_string()),
                license: "CC-BY-4.0".to_string(),
                source_url: Some("https://example.org/alice".to_string()),
                role: Some("creator".to_string()),
            }],
            c2pa_signature: Some(vec![0xDE, 0xAD, 0xBE, 0xEF]),
        }
    }

    #[test]
    fn test_wav_metadata_ixml_and_c2pa_roundtrip() {
        let wav = export_to_wav_pcm32f(&[0.0, 0.25, -0.25, 0.0], 48_000, 2).unwrap();
        let meta = sample_meta();
        let tagged = embed_wav_metadata(&wav, &meta).unwrap();
        let extracted = extract_wav_metadata(&tagged)
            .unwrap()
            .expect("meta present");
        assert_eq!(extracted.title, meta.title);
        assert_eq!(extracted.artist, meta.artist);
        assert_eq!(extracted.ai_mark, meta.ai_mark);
        assert_eq!(extracted.credits, meta.credits);
    }

    #[test]
    fn test_vorbis_comment_truncated_at_any_length_is_an_error_not_a_panic() {
        let block = encode_vorbis_comment_block(&sample_meta());
        for n in 0..block.len() {
            assert!(
                decode_vorbis_comment_block(&block[..n]).is_err(),
                "a block cut to {n} bytes decoded"
            );
        }
        assert!(decode_vorbis_comment_block(&block).is_ok());
    }

    #[test]
    fn test_vorbis_comment_and_id3v24_roundtrip() {
        let meta = sample_meta();
        let vorbis = encode_vorbis_comment_block(&meta);
        let dec_vorbis = decode_vorbis_comment_block(&vorbis).unwrap();
        assert_eq!(dec_vorbis.title, meta.title);
        assert_eq!(dec_vorbis.ai_mark, meta.ai_mark);
        assert_eq!(dec_vorbis.credits, meta.credits);

        let id3 = encode_id3v24_tag(&meta);
        let dec_id3 = decode_id3v24_tag(&id3).unwrap().expect("id3 present");
        assert_eq!(dec_id3.title, meta.title);
        assert_eq!(dec_id3.ai_mark, meta.ai_mark);
        assert_eq!(dec_id3.credits, meta.credits);
    }
}
