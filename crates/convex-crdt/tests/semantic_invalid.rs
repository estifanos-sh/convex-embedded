use std::{fs, path::PathBuf};

use crate::protocol::{Container, DeliveryOutcome, Group};
use serde::Deserialize;

#[path = "../src/codec_reference.rs"]
mod codec_reference;
#[path = "../src/limits_reference.rs"]
mod limits_reference;
#[path = "support/protocol.rs"]
mod protocol;
#[path = "../src/reference.rs"]
mod reference;
#[path = "../src/semantic_reference.rs"]
mod semantic_reference;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Corpus {
    format: String,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchCorpus {
    format: String,
    cases: Vec<BatchCase>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchCase {
    name: String,
    epoch: String,
    containers: Vec<Container>,
    accepted: Vec<Group>,
    attempt: Vec<Group>,
    corrected: Vec<Group>,
    expected: Expected,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    name: String,
    epoch: String,
    containers: Vec<Container>,
    accepted: Vec<Group>,
    attempt: Group,
    expected: Expected,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    code: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InvalidBytes {
    format: String,
    name: String,
    entrypoint: String,
    input_hex: String,
    expected: Expected,
}

fn corpus() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol/crdt/v1")
}

fn read<T: for<'de> Deserialize<'de>>(path: &str) -> T {
    serde_json::from_slice(
        &fs::read(corpus().join(path))
            .unwrap_or_else(|error| panic!("cannot read {path}: {error}")),
    )
    .unwrap_or_else(|error| panic!("invalid JSON {path}: {error}"))
}

fn decode_hex(value: &str) -> Vec<u8> {
    assert!(value.len().is_multiple_of(2));
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).expect("hex is ASCII");
            u8::from_str_radix(text, 16).expect("hex contains bytes")
        })
        .collect()
}

#[test]
fn rust_rejects_every_shared_semantic_vector_without_durable_state_change() {
    let corpus: Corpus = read("invalid/semantic/cross-reference-and-authoring.json");
    assert_eq!(corpus.format, "convex-crdt-semantic-invalid/v1");
    for case in corpus.cases {
        let mut subject =
            semantic_reference::SemanticSubject::new(case.epoch.clone(), case.containers.clone());
        for group in &case.accepted {
            let bytes = codec_reference::encode_group(group).unwrap_or_else(|error| {
                panic!("{} accepted group is not canonical: {error:?}", case.name)
            });
            assert_eq!(
                subject.deliver(&bytes),
                Ok(DeliveryOutcome::Applied {
                    activated: Vec::new()
                }),
                "{} accepted prefix failed",
                case.name
            );
        }
        let before_counts = subject.durable_counts();
        let before_observation = subject.observe();
        let bytes = codec_reference::encode_group(&case.attempt).unwrap_or_else(|error| {
            panic!("{} attempt is not canonical bytes: {error:?}", case.name)
        });
        let expected = semantic_reference::DeliveryError::Semantic(
            semantic_reference::validate(
                &case.epoch,
                &case.containers,
                &case
                    .accepted
                    .iter()
                    .cloned()
                    .chain(std::iter::once(case.attempt.clone()))
                    .collect::<Vec<_>>(),
            )
            .expect_err("shared semantic vector must be invalid"),
        );
        assert_eq!(
            match &expected {
                semantic_reference::DeliveryError::Semantic(code) => code.code(),
                semantic_reference::DeliveryError::Codec(_) => unreachable!(),
            },
            case.expected.code,
            "{} expected code is stale",
            case.name
        );
        assert_eq!(subject.deliver(&bytes), Err(expected), "{}", case.name);

        let mut reopened = subject.reopen();
        assert_eq!(reopened.durable_counts(), before_counts, "{}", case.name);
        assert_eq!(reopened.observe(), before_observation, "{}", case.name);
        assert!(
            matches!(
                reopened.deliver(&bytes),
                Err(semantic_reference::DeliveryError::Semantic(code))
                    if code.code() == case.expected.code
            ),
            "{} retry changed its semantic rejection",
            case.name
        );
        assert_eq!(reopened.durable_counts(), before_counts, "{}", case.name);
    }
}

fn encode_batch(case_name: &str, label: &str, groups: &[Group]) -> Vec<Vec<u8>> {
    groups
        .iter()
        .map(|group| {
            codec_reference::encode_group(group).unwrap_or_else(|error| {
                panic!("{case_name} {label} group is not canonical: {error:?}")
            })
        })
        .collect()
}

fn reject_batch_without_state_change(
    mut subject: semantic_reference::SemanticSubject,
    case: &BatchCase,
    attempt: &[Vec<u8>],
) -> (semantic_reference::SemanticSubject, (usize, usize)) {
    let before_counts = subject.durable_counts();
    let before_observation = subject.observe();
    let refs = attempt.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let expected = semantic_reference::validate(
        &case.epoch,
        &case.containers,
        &case
            .accepted
            .iter()
            .cloned()
            .chain(case.attempt.iter().cloned())
            .collect::<Vec<_>>(),
    )
    .expect_err("shared group-structure batch must be invalid");
    assert_eq!(expected.code(), case.expected.code, "{}", case.name);
    assert!(
        matches!(
            subject.deliver_batch(&refs),
            Err(semantic_reference::DeliveryError::Semantic(code))
                if code.code() == case.expected.code
        ),
        "{} invalid batch did not retain its exact code",
        case.name
    );
    assert_eq!(subject.durable_counts(), before_counts, "{}", case.name);
    assert_eq!(subject.observe(), before_observation, "{}", case.name);

    let mut reopened = subject.reopen();
    assert_eq!(reopened.durable_counts(), before_counts, "{}", case.name);
    assert_eq!(reopened.observe(), before_observation, "{}", case.name);
    assert!(
        matches!(
            reopened.deliver_batch(&refs),
            Err(semantic_reference::DeliveryError::Semantic(code))
                if code.code() == case.expected.code
        ),
        "{} exact invalid retry changed its code",
        case.name
    );
    assert_eq!(reopened.durable_counts(), before_counts, "{}", case.name);
    assert_eq!(reopened.observe(), before_observation, "{}", case.name);
    (reopened, before_counts)
}

#[test]
fn rust_accepts_corrected_adversarial_same_group_id_batches_after_atomic_rejection() {
    let corpus: BatchCorpus = read("invalid/semantic/group-structure.json");
    assert_eq!(corpus.format, "convex-crdt-semantic-batch-invalid/v1");
    for case in corpus.cases {
        let mut subject =
            semantic_reference::SemanticSubject::new(case.epoch.clone(), case.containers.clone());
        for bytes in encode_batch(&case.name, "accepted", &case.accepted) {
            assert_eq!(
                subject.deliver(&bytes),
                Ok(DeliveryOutcome::Applied {
                    activated: Vec::new()
                }),
                "{} accepted prefix failed",
                case.name
            );
        }
        assert_eq!(
            case.attempt
                .iter()
                .map(|group| &group.id)
                .collect::<Vec<_>>(),
            case.corrected
                .iter()
                .map(|group| &group.id)
                .collect::<Vec<_>>(),
            "{} corrected adversarial batch must reuse the rejected candidate's group ids",
            case.name
        );

        let attempt = encode_batch(&case.name, "attempt", &case.attempt);
        let (mut reopened, before_counts) =
            reject_batch_without_state_change(subject, &case, &attempt);
        let corrected = encode_batch(&case.name, "corrected", &case.corrected);
        let corrected_refs = corrected.iter().map(Vec::as_slice).collect::<Vec<_>>();
        assert_eq!(
            reopened.deliver_batch(&corrected_refs),
            Ok(DeliveryOutcome::Applied {
                activated: Vec::new()
            }),
            "{} corrected adversarial same-group-id batch did not apply",
            case.name
        );
        assert_eq!(
            reopened.durable_counts(),
            (
                before_counts.0 + case.corrected.len(),
                before_counts.1 + case.corrected.len()
            ),
            "{} corrected batch did not settle atomically",
            case.name
        );
    }
}

#[test]
fn codec_rejection_stays_distinct_from_semantic_rejection() {
    let vector: InvalidBytes = read("invalid/group-bytes/truncated.json");
    assert_eq!(vector.format, "convex-crdt-invalid/v1");
    assert_eq!(vector.entrypoint, "groupBytes");
    let mut subject = semantic_reference::SemanticSubject::new(
        "1".to_owned(),
        vec![Container {
            id: "value".to_owned(),
            kind: crate::protocol::ContainerKind::Register,
        }],
    );
    let error = subject
        .deliver(&decode_hex(&vector.input_hex))
        .expect_err("malformed bytes must fail before semantics");
    assert!(
        matches!(error, semantic_reference::DeliveryError::Codec(code) if code.code() == vector.expected.code),
        "{} did not remain a codec error",
        vector.name
    );
    assert_eq!(subject.reopen().durable_counts(), (0, 0));
}
