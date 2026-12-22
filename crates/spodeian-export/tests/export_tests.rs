use serde::{Deserialize, Serialize};
use spodeian_export::{
    escape_csv_field, export_to_compressed_bson, export_to_json, import_from_compressed_bson,
    import_from_json, parse_csv_line,
};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct TestRecord {
    id: u64,
    title: String,
    description: String,
    active: bool,
}

#[test]
fn test_csv_field_escaping() {
    assert_eq!(escape_csv_field("simple"), "simple");
    assert_eq!(escape_csv_field("with,comma"), "\"with,comma\"");
    assert_eq!(escape_csv_field("with\"quote"), "\"with\"\"quote\"");
    assert_eq!(escape_csv_field("with\nnewline"), "\"with\nnewline\"");
}

#[test]
fn test_csv_line_parsing() {
    let line = "1,\"Title, with comma\",\"Desc with \"\"quotes\"\"\",true";
    let fields = parse_csv_line(line);
    assert_eq!(fields.len(), 4);
    assert_eq!(fields[0], "1");
    assert_eq!(fields[1], "Title, with comma");
    assert_eq!(fields[2], "Desc with \"quotes\"");
    assert_eq!(fields[3], "true");
}

#[test]
fn test_json_roundtrip() {
    let record = TestRecord {
        id: 42,
        title: "Alpha".to_string(),
        description: "Benchmark item".to_string(),
        active: true,
    };
    let json_str = export_to_json(&record).expect("Failed to export json");
    let restored: TestRecord = import_from_json(&json_str).expect("Failed to import json");
    assert_eq!(record, restored);
}

#[test]
fn test_compressed_bson_roundtrip() {
    let record = TestRecord {
        id: 100,
        title: "Beta".to_string(),
        description: "Compressed BSON entity".to_string(),
        active: false,
    };
    let compressed_bytes = export_to_compressed_bson(&record).expect("Failed to export bson");
    assert!(!compressed_bytes.is_empty());
    let restored: TestRecord =
        import_from_compressed_bson(&compressed_bytes).expect("Failed to import bson");
    assert_eq!(record, restored);
}

mod proptests {
    use proptest::prelude::*;
    use spodeian_export::audio_meta::{
        AiContentMark, AudioMetadata, decode_id3v24_tag, decode_vorbis_comment_block,
        embed_wav_metadata, encode_id3v24_tag, encode_vorbis_comment_block, extract_wav_metadata,
        parse_c2pa_jumbf_manifest,
    };
    use spodeian_export::{
        ArchiveUnpackLimits, escape_csv_field, export_to_csv, export_to_wav_pcm16i,
        pack_zip_entries, parse_csv_line, parse_csv_line_borrowed, parse_csv_table,
        unpack_zip_bounded,
    };

    fn csv_cell() -> impl Strategy<Value = String> {
        prop::string::string_regex("[A-Za-z0-9,\"'._:-]{0,24}").unwrap()
    }

    fn safe_meta_text() -> impl Strategy<Value = String> {
        prop::string::string_regex("[A-Za-z0-9 _.,:-]{1,24}").unwrap()
    }

    fn arb_audio_meta() -> impl Strategy<Value = AudioMetadata> {
        (
            prop::option::of(safe_meta_text()),
            prop::option::of(safe_meta_text()),
            prop::option::of(safe_meta_text()),
            safe_meta_text(),
        )
            .prop_map(|(title, artist, comment, gen_name)| AudioMetadata {
                title,
                artist,
                comment,
                ai_mark: AiContentMark {
                    generator_name: gen_name,
                    ..AiContentMark::default()
                },
                credits: Vec::new(),
                c2pa_signature: None,
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn csv_escape_and_table_round_trip(
            fields in prop::collection::vec(csv_cell(), 1..=6),
            rows in prop::collection::vec(prop::collection::vec(csv_cell(), 3), 1..=4),
        ) {
            let line: String = fields
                .iter()
                .map(|f| escape_csv_field(f))
                .collect::<Vec<_>>()
                .join(",");
            let parsed = parse_csv_line(&line);
            let borrowed = parse_csv_line_borrowed(&line);
            prop_assert_eq!(&parsed, &fields);
            let borrowed_owned: Vec<String> = borrowed.into_iter().map(|c| c.into_owned()).collect();
            prop_assert_eq!(borrowed_owned, fields);

            let headers = ["c1", "c2", "c3"];
            let csv = export_to_csv(&headers, &rows);
            let (out_headers, out_rows) = parse_csv_table(&csv).expect("parse_csv_table");
            prop_assert_eq!(out_headers, headers.iter().map(|s| s.to_string()).collect::<Vec<_>>());
            prop_assert_eq!(out_rows, rows);
        }

        #[test]
        fn audio_meta_codecs_round_trip(meta in arb_audio_meta()) {
            let vorbis = encode_vorbis_comment_block(&meta);
            let decoded_vorbis = decode_vorbis_comment_block(&vorbis).expect("vorbis decode");
            prop_assert_eq!(decoded_vorbis.title, meta.title.clone());
            prop_assert_eq!(decoded_vorbis.artist, meta.artist.clone());
            prop_assert_eq!(decoded_vorbis.comment, meta.comment.clone());

            let id3 = encode_id3v24_tag(&meta);
            let decoded_id3 = decode_id3v24_tag(&id3).expect("id3 decode").expect("some id3");
            prop_assert_eq!(decoded_id3.title, meta.title.clone());
            prop_assert_eq!(decoded_id3.artist, meta.artist.clone());
            prop_assert_eq!(decoded_id3.comment, meta.comment.clone());

            let wav = export_to_wav_pcm16i(&[0.0, 0.25, -0.25], 44_100, 1).expect("wav");
            let embedded = embed_wav_metadata(&wav, &meta).expect("embed wav");
            let extracted = extract_wav_metadata(&embedded).expect("extract wav").expect("some wav meta");
            prop_assert_eq!(extracted.ai_mark.generator_name, meta.ai_mark.generator_name);
        }

        #[test]
        fn audio_meta_decoders_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..=256)) {
            let _ = decode_vorbis_comment_block(&bytes);
            let _ = decode_id3v24_tag(&bytes);
            let _ = extract_wav_metadata(&bytes);
            let _ = parse_c2pa_jumbf_manifest(&bytes);
        }

        #[test]
        fn zip_archive_round_trips_and_never_panics(
            entries in prop::collection::vec(
                (prop::string::string_regex("[a-z0-9_]{1,10}\\.txt").unwrap(), prop::collection::vec(any::<u8>(), 0..=128)),
                0..=5
            ),
            deflate in any::<bool>(),
            corrupt in prop::collection::vec(any::<u8>(), 0..=256),
        ) {
            let mut seen = std::collections::BTreeSet::new();
            let unique: Vec<(String, Vec<u8>)> = entries
                .into_iter()
                .filter(|(name, _)| seen.insert(name.clone()))
                .collect();
            let refs: Vec<(&str, &[u8])> = unique.iter().map(|(k, v)| (k.as_str(), v.as_slice())).collect();
            let packed = pack_zip_entries(&refs, deflate).expect("pack_zip_entries");
            let unpacked = unpack_zip_bounded(&packed, &ArchiveUnpackLimits::default()).expect("unpack");
            let unpacked_map: std::collections::BTreeMap<String, Vec<u8>> = unpacked.into_iter().collect();
            let expected_map: std::collections::BTreeMap<String, Vec<u8>> = unique.into_iter().collect();
            prop_assert_eq!(unpacked_map, expected_map);

            let _ = unpack_zip_bounded(&corrupt, &ArchiveUnpackLimits::default());
        }
    }
}
