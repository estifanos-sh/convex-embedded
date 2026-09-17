use crate::protocol::{CanonicalValue, Group, Operation};

#[path = "support/codec_reference.rs"]
mod codec_reference;
#[path = "support/limits_reference.rs"]
mod limits_reference;
#[path = "support/protocol.rs"]
mod protocol;

fn value_group(value: CanonicalValue) -> Group {
    Group {
        id: "a:1".to_owned(),
        actor_id: "a".to_owned(),
        counter: "1".to_owned(),
        epoch: "1".to_owned(),
        dependency_group_ids: Vec::new(),
        context_root: None,
        context: Vec::new(),
        operations: vec![Operation::RegisterAssign {
            id: "a:1:0".to_owned(),
            container_id: "value".to_owned(),
            value,
        }],
    }
}

fn write_varint(value: usize, output: &mut Vec<u8>) {
    merge::bytes::write_varint(value as u64, output);
}

fn write_string(value: &str, output: &mut Vec<u8>) {
    write_varint(value.len(), output);
    output.extend_from_slice(value.as_bytes());
}

fn declared_operations(count: usize) -> Vec<u8> {
    let mut bytes = Vec::new();
    for value in ["a", "1", "1"] {
        write_string(value, &mut bytes);
    }
    bytes.push(0);
    write_varint(count, &mut bytes);
    bytes
}

fn declared_owner_path(count: usize) -> Vec<u8> {
    let mut bytes = declared_operations(1);
    bytes.extend([0, 0]);
    write_string("a:1:0", &mut bytes);
    write_varint(count, &mut bytes);
    bytes
}

fn zero_base64(bytes: usize) -> String {
    let complete = bytes / 3;
    let remainder = bytes % 3;
    format!(
        "{}{}",
        "AAAA".repeat(complete),
        match remainder {
            0 => "",
            1 => "AA==",
            _ => "AAA=",
        }
    )
}

#[test]
fn rust_uses_shared_limits_and_checks_hostile_declared_counts_before_decode() {
    assert_eq!(
        codec_reference::CodecError::LimitExceeded.code(),
        "limitExceeded"
    );
    let limits = limits_reference::Limits::load().expect("shared limits decode");
    assert_eq!(limits.number("rawGroupBytes"), Ok(262_144));
    assert_eq!(limits.number("operationsPerGroup"), Ok(256));

    let hostile = vec![0; limits.number("rawGroupBytes").expect("raw limit") + 1];
    assert_eq!(
        codec_reference::decode_group(&hostile),
        Err(codec_reference::CodecError::LimitExceeded)
    );
    assert_eq!(
        codec_reference::decode_group(&declared_operations(257)),
        Err(codec_reference::CodecError::LimitExceeded)
    );
    assert_eq!(
        codec_reference::decode_group(&declared_owner_path(17)),
        Err(codec_reference::CodecError::LimitExceeded)
    );

    let array = value_group(CanonicalValue::Array {
        items: vec![CanonicalValue::Null; 8_193],
    });
    assert_eq!(
        codec_reference::decode_group(
            &codec_reference::encode_group(&array).expect("array encodes")
        ),
        Err(codec_reference::CodecError::LimitExceeded)
    );

    let mut references: Vec<_> = (0..4_097).map(|index| format!("r:1:0/{index}")).collect();
    references.sort();
    let reference_group = Group {
        operations: vec![Operation::TextRetract {
            id: "a:1:0".to_owned(),
            container_id: "text".to_owned(),
            scalar_ids: references,
        }],
        ..value_group(CanonicalValue::Null)
    };
    assert_eq!(
        codec_reference::decode_group(
            &codec_reference::encode_group(&reference_group).expect("references encode")
        ),
        Err(codec_reference::CodecError::LimitExceeded)
    );
}

#[test]
fn shared_limits_reject_legacy_oracle_sections() {
    assert!(limits_reference::Limits::decode(
        r#"{
              "rejectionCode": "limitExceeded",
              "limits": {},
              "legacyOracleLimits": {
                "status": "nonnormative-readable-oracle-only",
                "limits": {}
              }
            }"#,
    )
    .is_err(),);
}

#[test]
fn rust_decoded_meter_enforces_nesting_bytes_nodes_text_and_authored_aggregate() {
    let limits = limits_reference::Limits::load().expect("shared limits decode");

    let maximum = "115792089237316195423570985008687907853269984665640564039457584007913129639935";
    let over = "115792089237316195423570985008687907853269984665640564039457584007913129639936";
    for sign in ["", "-"] {
        let exact = Group {
            operations: vec![Operation::CountAdd {
                id: "a:1:0".to_owned(),
                container_id: "count".to_owned(),
                delta: format!("{sign}{maximum}"),
            }],
            ..value_group(CanonicalValue::Null)
        };
        assert!(limits.measure_group(&exact).is_ok());
        let one_over = Group {
            operations: vec![Operation::CountAdd {
                id: "a:1:0".to_owned(),
                container_id: "count".to_owned(),
                delta: format!("{sign}{over}"),
            }],
            ..value_group(CanonicalValue::Null)
        };
        assert!(limits.measure_group(&one_over).is_err());
    }

    let mut nested = CanonicalValue::Null;
    for _ in 0..17 {
        nested = CanonicalValue::Array {
            items: vec![nested],
        };
    }
    assert!(limits.measure_group(&value_group(nested)).is_err());

    let decoded = value_group(CanonicalValue::Bytes {
        base64: zero_base64(196_609),
    });
    assert!(limits.measure_group(&decoded).is_err());

    let nodes = value_group(CanonicalValue::Array {
        items: vec![CanonicalValue::Null; 8_193],
    });
    assert!(limits.measure_group(&nodes).is_err());

    let text = Group {
        operations: vec![Operation::TextInsert {
            id: "a:1:0".to_owned(),
            container_id: "text".to_owned(),
            after_scalar_id: None,
            text: "x".repeat(32_769),
        }],
        ..value_group(CanonicalValue::Null)
    };
    assert!(limits.measure_group(&text).is_err());

    let authored = value_group(CanonicalValue::String {
        value: "x".repeat(262_145),
    });
    assert!(limits.measure_group(&authored).is_err());
}

#[test]
fn rust_raw_group_exact_boundary_decodes_and_one_over_wins_before_magic() {
    let maximum = limits_reference::Limits::load()
        .expect("shared limits")
        .number("rawGroupBytes")
        .expect("raw limit");
    let mut group = value_group(CanonicalValue::String {
        value: String::new(),
    });
    let mut content = maximum
        - codec_reference::encode_group(&group)
            .expect("base encodes")
            .len();
    let exact = loop {
        let Operation::RegisterAssign { value, .. } = &mut group.operations[0] else {
            panic!("value fixture changed");
        };
        *value = CanonicalValue::String {
            value: "x".repeat(content),
        };
        let bytes = codec_reference::encode_group(&group).expect("boundary encodes");
        if bytes.len() == maximum {
            break bytes;
        }
        content = content + maximum - bytes.len();
    };
    assert_eq!(codec_reference::decode_group(&exact), Ok(group));
    let mut one_over = exact;
    one_over.push(0);
    assert_eq!(
        codec_reference::decode_group(&one_over),
        Err(codec_reference::CodecError::LimitExceeded)
    );
}
