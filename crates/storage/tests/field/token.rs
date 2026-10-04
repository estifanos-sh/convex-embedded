use merge::checkpoint::CausalScope;
use merge::token::{IdentityKind, IdentityTokenValue, TokenRefusal};

use storage::MergeToken;

const LINEAGE: [u8; 32] = [7; 32];

fn token(lineage: [u8; 32], raw: [u8; 26], kind: IdentityKind) -> MergeToken {
    let bytes = IdentityTokenValue {
        kind,
        field_lineage_key: lineage,
        raw_identity: raw,
    }
    .encode()
    .expect("encodes")
    .to_vec();
    MergeToken {
        key: IdentityTokenValue::key(&bytes),
        bytes,
    }
}

#[test]
fn a_token_names_exactly_this_field_and_kind() {
    let scope = CausalScope {
        lineage_key: LINEAGE,
    };
    let refusal = |token: MergeToken| {
        token
            .identity_at(scope, IdentityKind::Operation)
            .err()
            .map(TokenRefusal::code)
    };
    assert_eq!(
        refusal(token(LINEAGE, [0x0b; 26], IdentityKind::Operation)),
        None
    );
    assert_eq!(
        refusal(token([8; 32], [0x0b; 26], IdentityKind::Operation)),
        Some("scopeMismatch")
    );
    assert_eq!(
        refusal(token(LINEAGE, [0x0b; 26], IdentityKind::Node)),
        Some("wrongIdentityKind")
    );
    let mut forged = token(LINEAGE, [0x0b; 26], IdentityKind::Operation);
    forged.key = token(LINEAGE, [0x0c; 26], IdentityKind::Operation).key;
    assert_eq!(refusal(forged), Some("unknownIdentity"));
}

/// A token answers the device by scope for any drawn lineage and identity: accepted in its own
/// scope, `scopeMismatch` from another lineage, `wrongIdentityKind` for another kind, and
/// `unknownIdentity` or `unknownGroup` when its key was forged.
#[test]
fn identity_and_group_tokens_answer_by_scope() {
    use hegel::{generators as gs, TestCase};
    hegel::Hegel::new(|tc: TestCase| {
        let bytes = |count: usize| {
            tc.draw(
                gs::vecs(gs::integers::<u8>())
                    .min_size(count)
                    .max_size(count),
            )
        };
        let lineage: [u8; 32] = bytes(32).try_into().expect("32 bytes");
        let other: [u8; 32] = bytes(32).try_into().expect("32 bytes");
        let mut raw: [u8; 26] = bytes(26).try_into().expect("26 bytes");
        raw[0] |= 1;
        let mut moved = raw;
        moved[1] ^= 1;
        let group = tc.draw(gs::booleans());
        let token = |lineage: [u8; 32], raw: [u8; 26], kind: IdentityKind| -> MergeToken {
            let bytes = if group {
                let mut raw_group = [0; 24];
                raw_group.copy_from_slice(&raw[..24]);
                merge::token::GroupTokenValue {
                    field_lineage_key: lineage,
                    raw_group_id: raw_group,
                }
                .encode()
                .expect("group token")
                .to_vec()
            } else {
                IdentityTokenValue {
                    kind,
                    field_lineage_key: lineage,
                    raw_identity: raw,
                }
                .encode()
                .expect("identity token")
                .to_vec()
            };
            MergeToken {
                key: if group {
                    merge::token::GroupTokenValue::key(&bytes)
                } else {
                    IdentityTokenValue::key(&bytes)
                },
                bytes,
            }
        };
        let answer = |token: &MergeToken| {
            let scope = CausalScope {
                lineage_key: lineage,
            };
            let verdict = if group {
                token.group_at(scope).map(|_| ())
            } else {
                token
                    .identity_at(scope, IdentityKind::Operation)
                    .map(|_| ())
            };
            verdict.map_or_else(TokenRefusal::code, |()| "accepted")
        };
        let own = token(lineage, raw, IdentityKind::Operation);
        assert_eq!(answer(&own), "accepted");
        if other != lineage {
            assert_eq!(
                answer(&token(other, raw, IdentityKind::Operation)),
                "scopeMismatch"
            );
        }
        let mut forged = token(lineage, raw, IdentityKind::Operation);
        forged.key = token(lineage, moved, IdentityKind::Operation).key;
        assert_eq!(
            answer(&forged),
            if group {
                "unknownGroup"
            } else {
                "unknownIdentity"
            }
        );
        if !group {
            assert_eq!(
                answer(&token(lineage, raw, IdentityKind::Node)),
                "wrongIdentityKind"
            );
        }
    })
    .settings(
        hegel::Settings::new()
            .test_cases(200)
            .derandomize(true)
            .database(None),
    )
    .run();
}

/// A position token answers by the scope it was captured in, for any drawn lineage, container
/// and kind: accepted where it was captured, `scopeMismatch` from another lineage or container,
/// `wrongIdentityKind` for another kind, and `unknownIdentity` when its key was forged. Each is a
/// typed invalid argument.
#[test]
fn a_position_token_answers_by_scope() {
    use hegel::{generators as gs, TestCase};
    use merge::token::{PositionAffinity, PositionAnchor, PositionContainer, PositionKind};
    use storage::StorageError;
    hegel::Hegel::new(|tc: TestCase| {
        let bytes = |count: usize| {
            tc.draw(
                gs::vecs(gs::integers::<u8>())
                    .min_size(count)
                    .max_size(count),
            )
        };
        let lineage: [u8; 32] = bytes(32).try_into().expect("32 bytes");
        let other: [u8; 32] = bytes(32).try_into().expect("32 bytes");
        let kinds = [
            PositionKind::Sequence,
            PositionKind::Text,
            PositionKind::Tree,
        ];
        let kind = kinds[tc.draw(gs::integers::<usize>().max_value(2))];
        let another = kinds[(kinds.iter().position(|k| *k == kind).expect("kind") + 1) % 3];
        let mut raw: [u8; 26] = bytes(26).try_into().expect("26 bytes");
        raw[15] |= 1;
        let container = if tc.draw(gs::booleans()) {
            PositionContainer::Dynamic(raw)
        } else {
            PositionContainer::Root
        };
        let elsewhere = match container {
            PositionContainer::Root => PositionContainer::Dynamic(raw),
            PositionContainer::Dynamic(_) => PositionContainer::Root,
        };
        let token = |lineage: [u8; 32], kind: PositionKind| -> MergeToken {
            let bytes = merge::token::PositionTokenValue {
                field_lineage_key: lineage,
                container,
                kind,
                parent: None,
                affinity: PositionAffinity::Left,
                anchor: PositionAnchor::Start,
            }
            .encode()
            .expect("position token");
            MergeToken {
                key: merge::token::PositionTokenValue::key(&bytes),
                bytes,
            }
        };
        let answer = |token: &MergeToken, container: &PositionContainer| {
            let scope = CausalScope {
                lineage_key: lineage,
            };
            token
                .position_at(scope, container, kind)
                .map(|_| ())
                .map_err(|refusal| {
                    let error = StorageError::from(refusal);
                    assert_eq!(error.code(), "EMBEDDED_INVALID_ARGUMENT");
                    assert!(error
                        .to_string()
                        .ends_with(&format!("refused {}", refusal.code())));
                    refusal.code()
                })
                .map_or_else(|code| code, |()| "accepted")
        };
        let own = token(lineage, kind);
        assert_eq!(answer(&own, &container), "accepted");
        if other != lineage {
            assert_eq!(answer(&token(other, kind), &container), "scopeMismatch");
        }
        assert_eq!(answer(&own, &elsewhere), "scopeMismatch");
        assert_eq!(
            answer(&token(lineage, another), &container),
            "wrongIdentityKind"
        );
        let mut forged = token(lineage, kind);
        forged.key = token(lineage, another).key;
        assert_eq!(answer(&forged, &container), "unknownIdentity");
    })
    .settings(
        hegel::Settings::new()
            .test_cases(200)
            .derandomize(true)
            .database(None),
    )
    .run();
}
