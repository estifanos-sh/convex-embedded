use std::{fs, path::PathBuf};

#[path = "support/bundle.rs"]
mod bundle;

use bundle::{build_per_group_boundary_frame, decode_bundle, Corpus, PerGroupBoundaryExpected};

fn hex(bytes: &[u8]) -> String {
    merge::bytes::hex(bytes)
}

fn vu32(value: u32) -> Vec<u8> {
    merge::bytes::varint(u64::from(value))
}

fn group(counter: u64, operation_count: u16, exact_bytes: Option<usize>) -> Vec<u8> {
    let body = if let Some(exact_bytes) = exact_bytes {
        let provisional = exact_bytes - 75;
        let payload_bytes = exact_bytes - 73 - vu32(u32::try_from(provisional).unwrap()).len();
        let mut body = vec![1, 0, 6];
        body.extend(vu32(u32::try_from(payload_bytes).unwrap()));
        body.resize(body.len() + payload_bytes, 0);
        body
    } else {
        [1_u8, 0, 0].repeat(usize::from(operation_count))
    };
    let mut bytes = vec![0_u8; 70];
    let length = u32::try_from(70 + body.len()).unwrap();
    bytes[..4].copy_from_slice(&length.to_be_bytes());
    bytes[19] = 1;
    bytes[20..28].copy_from_slice(&counter.to_be_bytes());
    bytes[36..68].fill(0x42);
    bytes[68..70].copy_from_slice(&operation_count.to_be_bytes());
    bytes.extend(body);
    bytes
}

fn provisional(ordinal: u32) -> Vec<u8> {
    let mut bytes = vec![1_u8; 33];
    bytes[1..].fill(0);
    bytes[29..33].copy_from_slice(&ordinal.to_be_bytes());
    bytes
}

fn maximum_final() -> Vec<u8> {
    let mut bytes = vec![0];
    for (length, byte) in [(128_u32, b't'), (128, b'r'), (1024, b'f')] {
        bytes.extend(vu32(length));
        bytes.resize(bytes.len() + usize::try_from(length).unwrap(), byte);
    }
    bytes
}

fn frame(members: &[(Vec<u8>, Vec<u8>)]) -> String {
    let mut body = Vec::new();
    for (lineage, group) in members {
        body.extend(lineage);
        body.extend(u32::try_from(group.len()).unwrap().to_be_bytes());
        body.extend(group);
    }
    let mut bytes = Vec::new();
    bytes.extend(u32::try_from(6 + body.len()).unwrap().to_be_bytes());
    bytes.extend(u16::try_from(members.len()).unwrap().to_be_bytes());
    bytes.extend(body);
    hex(&bytes)
}

fn fixture() -> Corpus {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../protocol/merge/production-codec/bundle.json");
    let corpus: Corpus =
        serde_json::from_slice(&fs::read(path).expect("bundle fixture is readable"))
            .expect("strict bundle fixture");
    corpus
}

#[test]
fn canonical_bundle_vectors_match() {
    let corpus = fixture();
    for vector in &corpus.valid {
        let decoded = decode_bundle(&vector.frame_hex, corpus.limits)
            .unwrap_or_else(|error| panic!("{}: {error}", vector.name));
        assert_eq!(
            decoded.fingerprint_hex, vector.expected_fingerprint_hex,
            "{}",
            vector.name
        );
        assert_eq!(decoded.members, vector.expected_members, "{}", vector.name);
    }
}

#[test]
fn duplicate_identity_classification_matches() {
    let corpus = fixture();
    for vector in &corpus.invalid {
        assert_eq!(
            decode_bundle(&vector.frame_hex, corpus.limits).expect_err(&vector.name),
            vector.expected,
            "{}",
            vector.name
        );
    }
}

#[test]
fn per_group_admission_boundary_is_derived_from_complete_bytes() {
    let corpus = fixture();
    for test_case in &corpus.per_group_boundary_cases {
        let frame = build_per_group_boundary_frame(test_case)
            .unwrap_or_else(|error| panic!("{}: {error}", test_case.name));
        assert_eq!(
            frame.len() / 2,
            43 + test_case.group_bytes,
            "{}",
            test_case.name
        );
        match &test_case.expected {
            PerGroupBoundaryExpected::Valid {
                fingerprint_hex,
                members,
            } => {
                let actual = decode_bundle(&frame, corpus.limits)
                    .unwrap_or_else(|error| panic!("{}: {error}", test_case.name));
                assert_eq!(
                    &actual.fingerprint_hex, fingerprint_hex,
                    "{}",
                    test_case.name
                );
                assert_eq!(&actual.members, members, "{}", test_case.name);
            }
            PerGroupBoundaryExpected::Rejected { code } => assert_eq!(
                decode_bundle(&frame, corpus.limits).expect_err(&test_case.name),
                *code,
                "{}",
                test_case.name
            ),
        }
    }
}

#[test]
fn framing_precedence_and_malformed_lineage_match() {
    let corpus = fixture();
    let valid = &corpus.valid[0].frame_hex;
    let replace =
        |at: usize, value: &str| format!("{}{}{}", &valid[..at], value, &valid[at + value.len()..]);
    assert_eq!(
        decode_bundle(&replace(0, "ffffffff"), corpus.limits),
        Err("limitExceeded".into())
    );
    assert_eq!(
        decode_bundle(&replace(0, "00000000"), corpus.limits),
        Err("declaredLengthMismatch".into())
    );
    assert_eq!(
        decode_bundle(&replace(12, "02"), corpus.limits),
        Err("unknownLineageTag".into())
    );
    assert_eq!(
        decode_bundle(&replace(16, "ff"), corpus.limits),
        Err("invalidUtf8".into())
    );
    let length = u32::from_str_radix(&valid[..8], 16).unwrap() + 1;
    let trailing = format!("{length:08x}{}00", &valid[8..]);
    assert_eq!(
        decode_bundle(&trailing, corpus.limits),
        Err("trailingBytes".into())
    );
    assert_eq!(
        decode_bundle(
            &frame(&[(vec![0, 0, 1, b'r', 1, b'f'], group(1, 1, None))]),
            corpus.limits
        ),
        Err("emptyLineagePart".into())
    );
}

#[test]
fn aggregate_boundaries_are_derived_from_bytes() {
    let corpus = fixture();
    let shared = provisional(0);
    let members: Vec<_> = (1..=256)
        .map(|counter| (shared.clone(), group(counter, 4, None)))
        .collect();
    assert!(decode_bundle(&frame(&members), corpus.limits).is_ok());
    assert_eq!(
        decode_bundle("000000060101", corpus.limits),
        Err("limitExceeded".into())
    );
    let mut too_many_operations = members.clone();
    too_many_operations[0] = (shared.clone(), group(1, 5, None));
    assert_eq!(
        decode_bundle(&frame(&too_many_operations), corpus.limits),
        Err("limitExceeded".into())
    );

    let lineages: Vec<_> = (0..64)
        .map(|ordinal| (provisional(ordinal), group(u64::from(ordinal) + 1, 1, None)))
        .collect();
    assert!(decode_bundle(&frame(&lineages), corpus.limits).is_ok());
    let mut too_many_lineages = lineages;
    too_many_lineages.push((provisional(64), group(65, 1, None)));
    assert_eq!(
        decode_bundle(&frame(&too_many_lineages), corpus.limits),
        Err("limitExceeded".into())
    );

    let mut raw: Vec<_> = (1..=256)
        .map(|counter| (shared.clone(), group(counter, 1, Some(4096))))
        .collect();
    assert_eq!(
        raw.iter().map(|(_, group)| group.len()).sum::<usize>(),
        1_048_576
    );
    assert!(decode_bundle(&frame(&raw), corpus.limits).is_ok());
    raw[0] = (shared, group(1, 1, Some(4097)));
    assert_eq!(
        decode_bundle(&frame(&raw), corpus.limits),
        Err("limitExceeded".into())
    );

    let largest: Vec<_> = (1..=256)
        .map(|counter| (maximum_final(), group(counter, 1, Some(4096))))
        .collect();
    let largest_frame = frame(&largest);
    assert_eq!(largest_frame.len() / 2, corpus.limits.frame_bytes - 5);
    assert!(decode_bundle(&largest_frame, corpus.limits).is_ok());
}
