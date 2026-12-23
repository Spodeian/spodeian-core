use spodeian_provenance::{
    BinaryAttributionDictionary, EligibilityDenial, HostPolicyEntry, HostPolicyTable, HostVerdict,
    LedgerEntry, LedgerRecord, LedgerTombstone, LicenseEvidence, LicenseVerifier, ProvenanceError,
    RattDictionary, RattInfluenceInput, RattRecordInput, RightsReservations, SourceOrigin,
    SubmissionIntent, SubmitterCredit, TombstoneReason, active_records,
    commercial_training_eligible, compile_ratt_v2, compile_ratt_v2_from_ledger, parse_ledger_jsonl,
    render_attributions_txt, validate_ledger,
};

fn sample_record(id: &str, license: &str, origin: SourceOrigin, warranty: bool) -> LedgerRecord {
    LedgerRecord {
        id: id.to_string(),
        title: format!("Sample {id}"),
        author: "Contributor".to_string(),
        origin,
        license_spdx: license.to_string(),
        source_url: Some(format!("https://example.org/{id}")),
        sha256: format!("hash-{id}"),
        duration_secs: 12.5,
        sample_rate_hz: 48_000,
        surface: Some("tin_roof".to_string()),
        rights_warranty: warranty,
        ingested_at_unix: 1_700_000_000,
        host_uploader: None,
        submitter: None,
        intent: SubmissionIntent::Grant,
        agreement_version: None,
        license_evidence: None,
        rights_reservations: RightsReservations::default(),
        tombstone: None,
    }
}

#[test]
fn test_whole_token_license_verifier_and_cc_urls() {
    let v = LicenseVerifier::commercial_safe_default();
    assert!(v.is_allowed("CC0-1.0"));
    assert!(v.is_allowed("CC0 1.0 Universal"));
    assert!(v.is_allowed("https://creativecommons.org/publicdomain/zero/1.0/"));
    assert!(v.is_allowed("http://creativecommons.org/publicdomain/mark/1.0/"));
    assert!(v.is_allowed("http://creativecommons.org/licenses/publicdomain/"));
    assert!(v.is_allowed("cc_by_4.0"));
    assert!(v.is_allowed("Attribution 4.0 International"));
    assert!(v.is_allowed("https://creativecommons.org/licenses/by/4.0/"));
    assert!(v.is_allowed("CC BY 3.0"));
    assert!(v.is_allowed("https://creativecommons.org/licenses/by/3.0/"));
    assert!(v.is_allowed("Synthetic"));
    assert!(v.is_allowed("Spodeian-D4"));

    // Forbidden clauses & URLs must be rejected cleanly
    assert!(!v.is_allowed("CC-BY-NC-4.0"));
    assert!(!v.is_allowed("CC-BY-NC-SA-4.0"));
    assert!(!v.is_allowed("CC-BY-ND-4.0"));
    assert!(!v.is_allowed("https://creativecommons.org/licenses/by-nc-nd/3.0/"));
    assert!(!v.is_allowed("https://creativecommons.org/licenses/by-sa/4.0/"));
    assert!(!v.is_allowed("CC-BY 2.0"));
    assert!(!v.is_allowed("All Rights Reserved"));
    assert!(!v.is_allowed(""));

    // Whole-token matching: Unlicense / Standard don't trip nc / nd substrings in software mode
    let sw = LicenseVerifier::software_and_weights_commercial_default();
    assert!(sw.is_allowed("Unlicense"));
    assert!(!v.is_allowed("Standard License"));
    assert!(!v.requires_attribution("https://creativecommons.org/publicdomain/zero/1.0/"));
    assert!(v.requires_attribution("https://creativecommons.org/licenses/by/4.0/"));
}

#[test]
fn test_validate_ledger_enforces_warranty_duplicates_and_licenses() {
    let v = LicenseVerifier::default();
    let ok = vec![
        sample_record("a1", "CC0-1.0", SourceOrigin::Freesound, false),
        sample_record("a2", "Spodeian-D4", SourceOrigin::ContributorGrant, true),
    ];
    validate_ledger(&ok, &v).expect("valid ledger");

    let missing_warranty = vec![sample_record(
        "a3",
        "Spodeian-D4",
        SourceOrigin::ContributorGrant,
        false,
    )];
    assert!(matches!(
        validate_ledger(&missing_warranty, &v),
        Err(ProvenanceError::MissingRightsWarranty(_))
    ));

    let bad_license = vec![sample_record(
        "a4",
        "CC-BY-NC-4.0",
        SourceOrigin::Freesound,
        false,
    )];
    assert!(matches!(
        validate_ledger(&bad_license, &v),
        Err(ProvenanceError::DisallowedLicense { .. })
    ));
}

#[test]
fn test_render_attributions_roles_opt_in_and_tombstones() {
    let v = LicenseVerifier::default();
    let mut r1 = sample_record("z9", "CC-BY-4.0", SourceOrigin::Freesound, false);
    r1.host_uploader = Some("ArchiveUploader".to_string());
    r1.submitter = Some(SubmitterCredit {
        name: "SilentHelper".to_string(),
        credit_opt_in: false,
    });

    let mut r2 = sample_record("b2", "CC-BY-3.0", SourceOrigin::ExternalVerified, false);
    r2.submitter = Some(SubmitterCredit {
        name: "VisibleCurator".to_string(),
        credit_opt_in: true,
    });

    let mut tombstoned = sample_record("c3", "CC-BY-4.0", SourceOrigin::Freesound, false);
    tombstoned.tombstone = Some(LedgerTombstone {
        target_id: "c3".to_string(),
        reason: TombstoneReason::CreatorWithdrawal,
        recorded_at_unix: 1_700_000_500,
        note: None,
    });

    let mut show_only = sample_record("d4", "CC-BY-4.0", SourceOrigin::ContributorGrant, false);
    show_only.intent = SubmissionIntent::ShowOnly;

    let records = vec![
        r1,
        sample_record("a1", "CC0-1.0", SourceOrigin::Freesound, false),
        r2,
        tombstoned,
        show_only,
    ];

    let cc_by_only = render_attributions_txt(&records, &v, false);
    assert!(!cc_by_only.contains("[a1]"));
    assert!(!cc_by_only.contains("[c3]"));
    assert!(!cc_by_only.contains("[d4]"));
    assert!(cc_by_only.contains("(uploaded by ArchiveUploader)"));
    assert!(!cc_by_only.contains("SilentHelper"));
    assert!(cc_by_only.contains("(suggested by VisibleCurator)"));

    let b2_pos = cc_by_only.find("[b2]").expect("b2 present");
    let z9_pos = cc_by_only.find("[z9]").expect("z9 present");
    assert!(b2_pos < z9_pos);
}

#[test]
fn test_v1_jsonl_backward_compat_and_append_only_tombstones() {
    let v1_json = r#"{"id":"legacy1","title":"Legacy Clip","author":"Pat","origin":"freesound","license_spdx":"CC-BY-4.0","source_url":"https://freesound.org/s/1","sha256":"111122223333444455556666777788889999aaaabbbbccccddddeeeeffff0000","duration_secs":10.0,"sample_rate_hz":48000,"surface":"foliage","rights_warranty":false,"ingested_at_unix":1700000000}"#;
    let rec: LedgerRecord = serde_json::from_str(v1_json).expect("v1 json deserializes");
    assert_eq!(rec.intent, SubmissionIntent::Grant);
    assert!(!rec.is_tombstoned());

    let tomb_json = serde_json::to_string(&LedgerEntry::Tombstone(LedgerTombstone {
        target_id: "legacy1".to_string(),
        reason: TombstoneReason::RightsTakedown,
        recorded_at_unix: 1_700_001_000,
        note: Some("withdrawn".to_string()),
    }))
    .unwrap();

    let v2_rec = sample_record(
        "active2",
        "CC0-1.0",
        SourceOrigin::PublicDomainArchive,
        false,
    );
    let v2_json = serde_json::to_string(&LedgerEntry::Record(Box::new(v2_rec))).unwrap();
    let jsonl = format!("{v1_json}\n{v2_json}\n{tomb_json}\n");

    let entries = parse_ledger_jsonl(&jsonl).expect("parse mixed v1+v2 jsonl");
    let active = active_records(&entries);
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, "active2");
}

#[test]
fn test_commercial_eligibility_host_policy_and_rights_reservations() {
    let verifier = LicenseVerifier::commercial_safe_default();
    let mut hosts = HostPolicyTable::new();
    hosts.upsert(HostPolicyEntry {
        host: "commons.wikimedia.org".to_string(),
        verdict: HostVerdict::Allow,
        commercial_agreement_active: false,
        notes: None,
    });
    hosts.upsert(HostPolicyEntry {
        host: "freesound.org".to_string(),
        verdict: HostVerdict::Conditional,
        commercial_agreement_active: false,
        notes: Some("needs commercial API agreement".to_string()),
    });
    hosts.upsert(HostPolicyEntry {
        host: "archive.org".to_string(),
        verdict: HostVerdict::Quarantine,
        commercial_agreement_active: false,
        notes: None,
    });

    // Subdomain matching & fail-closed unlisted host
    assert!(hosts.allows_commercial_training("https://upload.commons.wikimedia.org/file.wav"));
    assert!(!hosts.allows_commercial_training("freesound.org"));
    assert!(!hosts.allows_commercial_training("archive.org"));
    assert_eq!(
        hosts.verdict_for("unknown.host.invalid"),
        HostVerdict::Reject
    );
    assert!(!hosts.allows_commercial_training("unknown.host.invalid"));

    let mut rec = sample_record("w1", "CC-BY-4.0", SourceOrigin::ExternalVerified, false);
    rec.intent = SubmissionIntent::LinkSuggestion;
    rec.source_url = Some("https://commons.wikimedia.org/wiki/File:Rain.wav".to_string());
    // LinkSuggestion without evidence fails
    assert_eq!(
        commercial_training_eligible(&rec, &verifier, Some(&hosts)),
        Err(EligibilityDenial::MissingHostEvidence)
    );

    rec.license_evidence = Some(LicenseEvidence {
        host: "commons.wikimedia.org".to_string(),
        api_response_sha256: "deadbeef".to_string(),
        retrieved_at_unix: 1_700_000_100,
        license_url: Some("https://creativecommons.org/licenses/by/4.0/".to_string()),
    });
    assert!(commercial_training_eligible(&rec, &verifier, Some(&hosts)).is_ok());

    // Rights reservations block training
    rec.rights_reservations.gen_ai_preference = Some("no-additional-preferences".to_string());
    assert!(commercial_training_eligible(&rec, &verifier, Some(&hosts)).is_ok());

    rec.rights_reservations.gen_ai_preference = Some("opt-out".to_string());
    assert_eq!(
        commercial_training_eligible(&rec, &verifier, Some(&hosts)),
        Err(EligibilityDenial::RightsReserved)
    );
    rec.rights_reservations.gen_ai_preference = None;
    rec.rights_reservations.tdm_reservation = true;
    assert_eq!(
        commercial_training_eligible(&rec, &verifier, Some(&hosts)),
        Err(EligibilityDenial::RightsReserved)
    );

    // Conditional host flips when commercial agreement activates
    rec.rights_reservations.tdm_reservation = false;
    rec.license_evidence.as_mut().unwrap().host = "freesound.org".to_string();
    assert_eq!(
        commercial_training_eligible(&rec, &verifier, Some(&hosts)),
        Err(EligibilityDenial::HostNotEligible {
            host: "freesound.org".to_string(),
            verdict: HostVerdict::Conditional,
        })
    );
    hosts.upsert(HostPolicyEntry {
        host: "freesound.org".to_string(),
        verdict: HostVerdict::Conditional,
        commercial_agreement_active: true,
        notes: None,
    });
    assert!(commercial_training_eligible(&rec, &verifier, Some(&hosts)).is_ok());
}

#[test]
fn test_ratt_v2_roundtrip_influence_and_ledger_tombstones() {
    let sha_a = "33d42b8fdf937be8447280852779b790898fb575bb49cc00233f6eafce8d9235";
    let sha_b = "78522c77fe791a2aed8221cb387699ae4c4c9acc1361d89b82cad1e99fd0ec52";
    let sha_c = "111122223333444455556666777788889999aaaabbbbccccddddeeeeffff0000";

    let records = vec![
        RattRecordInput {
            sha256_hex: sha_a.to_string(),
            creator: "Alice Recordist".to_string(),
            license: "CC-BY-4.0".to_string(),
            license_tier: 4,
            category: "canvas_tent".to_string(),
            host_uploader: Some("ArchiveOrg".to_string()),
            submitter: Some("HiddenSubmitter".to_string()),
            submitter_credit_opt_in: false,
            source_url: Some("https://example.org/alice".to_string()),
            intent: SubmissionIntent::LinkSuggestion,
        },
        RattRecordInput {
            sha256_hex: sha_b.to_string(),
            creator: "Bob Engineer".to_string(),
            license: "Spodeian-D4".to_string(),
            license_tier: 6,
            category: "tin_roof".to_string(),
            host_uploader: None,
            submitter: Some("PublicSubmitter".to_string()),
            submitter_credit_opt_in: true,
            source_url: None,
            intent: SubmissionIntent::Grant,
        },
        RattRecordInput {
            sha256_hex: sha_c.to_string(),
            creator: "Charlie Field".to_string(),
            license: "CC0-1.0".to_string(),
            license_tier: 5,
            category: "foliage".to_string(),
            host_uploader: None,
            submitter: None,
            submitter_credit_opt_in: false,
            source_url: None,
            intent: SubmissionIntent::Grant,
        },
    ];

    let influences = vec![
        RattInfluenceInput {
            sha256_hex: sha_a.to_string(),
            probe_label: "tin_roof".to_string(),
            score: 0.21,
            checkpoint_count: 4,
        },
        RattInfluenceInput {
            sha256_hex: sha_b.to_string(),
            probe_label: "tin_roof".to_string(),
            score: 0.89,
            checkpoint_count: 4,
        },
        RattInfluenceInput {
            sha256_hex: "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
                .to_string(),
            probe_label: "tin_roof".to_string(),
            score: 0.99,
            checkpoint_count: 4,
        },
    ];

    let bytes = compile_ratt_v2(records, influences);
    let dict = BinaryAttributionDictionary::new(&bytes).expect("valid RATT v2");
    assert_eq!(dict.version(), 2);
    assert_eq!(dict.len(), 3);
    assert!(!dict.is_empty());
    assert_eq!(dict.influence_len(), 2);

    let alice = dict.lookup_by_hex(sha_a).expect("alice found");
    assert_eq!(alice.creator, "Alice Recordist");
    assert_eq!(alice.host_uploader, Some("ArchiveOrg"));
    assert_eq!(alice.submitter, None);
    assert_eq!(alice.intent, SubmissionIntent::LinkSuggestion);

    let bob = dict.lookup_by_hex(&sha_b[..32]).expect("bob prefix found");
    assert_eq!(bob.submitter, Some("PublicSubmitter"));
    assert!(bob.submitter_credit_opt_in);

    // Sorted order: Charlie (1111), Alice (33d4), Bob (7852)
    let items: Vec<_> = dict.iter().collect();
    assert_eq!(items[0].creator, "Charlie Field");
    assert_eq!(items[1].creator, "Alice Recordist");
    assert_eq!(items[2].creator, "Bob Engineer");

    // TracIn influences sorted descending by score for probe "tin_roof"
    let top_tin: Vec<_> = dict.influence_for_probe("tin_roof").collect();
    assert_eq!(top_tin.len(), 2);
    assert_eq!(
        dict.get(top_tin[0].entry_index as usize).unwrap().creator,
        "Bob Engineer"
    );
    assert!((top_tin[0].score - 0.89).abs() < 1e-6);
    assert_eq!(
        dict.get(top_tin[1].entry_index as usize).unwrap().creator,
        "Alice Recordist"
    );

    // Compile from ledger drops tombstoned record + its influence
    let mut rec_a = sample_record("a", "CC-BY-4.0", SourceOrigin::Freesound, false);
    rec_a.sha256 = sha_a.to_string();
    rec_a.author = "Alice Recordist".to_string();
    let mut rec_b = sample_record("b", "CC0-1.0", SourceOrigin::Freesound, false);
    rec_b.sha256 = sha_b.to_string();
    rec_b.author = "Bob Engineer".to_string();
    let entries = vec![
        LedgerEntry::Record(Box::new(rec_a)),
        LedgerEntry::Record(Box::new(rec_b)),
        LedgerEntry::Tombstone(LedgerTombstone {
            target_id: "a".to_string(),
            reason: TombstoneReason::CreatorWithdrawal,
            recorded_at_unix: 1_700_002_000,
            note: None,
        }),
    ];
    let ledger_bytes = compile_ratt_v2_from_ledger(
        &entries,
        vec![
            RattInfluenceInput {
                sha256_hex: sha_a.to_string(),
                probe_label: "tin_roof".to_string(),
                score: 0.7,
                checkpoint_count: 2,
            },
            RattInfluenceInput {
                sha256_hex: sha_b.to_string(),
                probe_label: "tin_roof".to_string(),
                score: 0.4,
                checkpoint_count: 2,
            },
        ],
        |_| 5,
    );
    let ledger_dict = RattDictionary::new(&ledger_bytes).expect("ledger RATT v2");
    assert_eq!(ledger_dict.len(), 1);
    assert_eq!(ledger_dict.influence_len(), 1);
    assert!(ledger_dict.lookup_by_hex(sha_a).is_none());
    assert!(ledger_dict.lookup_by_hex(sha_b).is_some());

    // Corrupt / truncated / overflow checks
    assert!(RattDictionary::new(&[]).is_none());
    assert!(RattDictionary::new(b"RATT").is_none());
    assert!(RattDictionary::new(b"NOPE000000").is_none());
    let mut overflow_v2 = vec![0u8; 20];
    overflow_v2[0..4].copy_from_slice(b"RATT");
    overflow_v2[4..6].copy_from_slice(&2u16.to_le_bytes());
    overflow_v2[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(RattDictionary::new(&overflow_v2).is_none());
}

mod proptests {
    use proptest::prelude::*;
    use spodeian_provenance::SubmissionIntent;
    use spodeian_provenance::ratt::{
        RattDictionary, RattInfluenceInput, RattRecordInput, compile_ratt_v2,
    };

    fn hex64() -> impl Strategy<Value = String> {
        prop::string::string_regex("[0-9a-f]{64}").unwrap()
    }

    fn safe_str() -> impl Strategy<Value = String> {
        prop::string::string_regex("[a-zA-Z0-9_-]{1,16}").unwrap()
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn ratt_v2_round_trips_and_looks_up(
            records in prop::collection::vec((hex64(), safe_str(), safe_str(), any::<u8>(), safe_str()), 1..=6),
            probe in safe_str(),
            score in -10.0f32..=10.0f32,
            checkpoints in any::<u16>(),
        ) {
            let mut seen_prefixes = std::collections::BTreeSet::new();
            let mut inputs = Vec::new();
            for (sha, creator, license, tier, cat) in records {
                if seen_prefixes.insert(sha[..32].to_string()) {
                    inputs.push(RattRecordInput {
                        sha256_hex: sha,
                        creator,
                        license,
                        license_tier: tier,
                        category: cat,
                        host_uploader: None,
                        submitter: None,
                        submitter_credit_opt_in: false,
                        source_url: None,
                        intent: SubmissionIntent::Grant,
                    });
                }
            }
            let influences = vec![RattInfluenceInput {
                sha256_hex: inputs[0].sha256_hex.clone(),
                probe_label: probe,
                score,
                checkpoint_count: checkpoints,
            }];

            let bytes = compile_ratt_v2(inputs.clone(), influences);
            let dict = RattDictionary::new(&bytes).expect("valid RATT v2");
            prop_assert_eq!(dict.len(), inputs.len());
            prop_assert_eq!(dict.influence_len(), 1);
            for rec in &inputs {
                let found = dict.lookup_by_hex(&rec.sha256_hex).expect("lookup_by_hex");
                prop_assert_eq!(found.creator, rec.creator.as_str());
                prop_assert_eq!(found.license, rec.license.as_str());
                let by_prefix = dict.lookup_by_prefix(found.sha_prefix).expect("lookup_by_prefix");
                prop_assert_eq!(by_prefix.creator, rec.creator.as_str());
            }
        }

        #[test]
        fn ratt_dictionary_never_panics_on_arbitrary_bytes(bytes in prop::collection::vec(any::<u8>(), 0..=256)) {
            let _ = RattDictionary::new(&bytes);
        }
    }
}
