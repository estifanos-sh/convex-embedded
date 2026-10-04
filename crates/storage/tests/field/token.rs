use merge::checkpoint::CausalScope;
use merge::token::{IdentityKind, IdentityTokenValue, TokenRefusal};

use storage::MergeToken;

const LINEAGE: [u8; 32] = [7; 32];

fn token(lineage: [u8; 32], epoch: u64, kind: IdentityKind) -> MergeToken {
    let bytes = IdentityTokenValue {
        kind,
        field_lineage_key: lineage,
        epoch,
        raw_identity: [0x0b; 26],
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
fn a_token_names_exactly_this_field_epoch_and_kind() {
    let scope = CausalScope {
        lineage_key: LINEAGE,
        epoch: 3,
    };
    let refusal = |token: MergeToken| {
        token
            .identity_at(scope, IdentityKind::Operation)
            .err()
            .map(TokenRefusal::code)
    };
    assert_eq!(refusal(token(LINEAGE, 3, IdentityKind::Operation)), None);
    assert_eq!(
        refusal(token(LINEAGE, 2, IdentityKind::Operation)),
        Some("foreignEpoch")
    );
    assert_eq!(
        refusal(token(LINEAGE, 4, IdentityKind::Operation)),
        Some("foreignEpoch")
    );
    assert_eq!(
        refusal(token([8; 32], 3, IdentityKind::Operation)),
        Some("scopeMismatch")
    );
    assert_eq!(
        refusal(token(LINEAGE, 3, IdentityKind::Node)),
        Some("wrongIdentityKind")
    );
    let mut forged = token(LINEAGE, 2, IdentityKind::Operation);
    forged.key = token(LINEAGE, 3, IdentityKind::Operation).key;
    assert_eq!(refusal(forged), Some("unknownIdentity"));
}

/// A token answers the device by scope for any drawn lineage, epochs and identity: accepted
/// in its own scope and after a fresh read at a restored epoch, `scopeMismatch` from another
/// lineage, `foreignEpoch` after a restore, `wrongIdentityKind` for another kind, and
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
        let source = tc.draw(gs::integers::<u64>().max_value(u64::MAX - 1));
        let restored = source + 1;
        let mut raw: [u8; 26] = bytes(26).try_into().expect("26 bytes");
        raw[0] |= 1;
        let group = tc.draw(gs::booleans());
        let token = |lineage: [u8; 32], epoch: u64, kind: IdentityKind| -> MergeToken {
            let bytes = if group {
                let mut raw_group = [0; 24];
                raw_group.copy_from_slice(&raw[..24]);
                merge::token::GroupTokenValue {
                    field_lineage_key: lineage,
                    epoch,
                    raw_group_id: raw_group,
                }
                .encode()
                .expect("group token")
                .to_vec()
            } else {
                IdentityTokenValue {
                    kind,
                    field_lineage_key: lineage,
                    epoch,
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
        let answer = |token: &MergeToken, epoch: u64| {
            let scope = CausalScope {
                lineage_key: lineage,
                epoch,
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
        let own = token(lineage, source, IdentityKind::Operation);
        assert_eq!(answer(&own, source), "accepted");
        if other != lineage {
            assert_eq!(
                answer(&token(other, source, IdentityKind::Operation), source),
                "scopeMismatch"
            );
        }
        let mut forged = token(lineage, source, IdentityKind::Operation);
        forged.key = token(lineage, restored, IdentityKind::Operation).key;
        assert_eq!(
            answer(&forged, source),
            if group {
                "unknownGroup"
            } else {
                "unknownIdentity"
            }
        );
        assert_eq!(answer(&own, restored), "foreignEpoch");
        assert_eq!(
            answer(&token(lineage, restored, IdentityKind::Operation), restored),
            "accepted"
        );
        if !group {
            assert_eq!(
                answer(&token(lineage, source, IdentityKind::Node), source),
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

/// A position token answers by the scope it was captured in, for any drawn lineage, epoch,
/// container and kind: accepted where it was captured, `scopeMismatch` from another lineage or
/// container, `foreignEpoch` at another epoch, `wrongIdentityKind` for another kind, and
/// `unknownIdentity` when its key was forged. Each is a typed invalid argument.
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
        let epoch = tc.draw(gs::integers::<u64>().max_value(u64::MAX - 1));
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
        let token = |lineage: [u8; 32], epoch: u64, kind: PositionKind| -> MergeToken {
            let bytes = merge::token::PositionTokenValue {
                field_lineage_key: lineage,
                epoch,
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
        let answer = |token: &MergeToken, epoch: u64, container: &PositionContainer| {
            let scope = CausalScope {
                lineage_key: lineage,
                epoch,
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
        let own = token(lineage, epoch, kind);
        assert_eq!(answer(&own, epoch, &container), "accepted");
        if other != lineage {
            assert_eq!(
                answer(&token(other, epoch, kind), epoch, &container),
                "scopeMismatch"
            );
        }
        assert_eq!(answer(&own, epoch, &elsewhere), "scopeMismatch");
        assert_eq!(answer(&own, epoch + 1, &container), "foreignEpoch");
        assert_eq!(
            answer(&token(lineage, epoch, another), epoch, &container),
            "wrongIdentityKind"
        );
        let mut forged = token(lineage, epoch, kind);
        forged.key = token(lineage, epoch + 1, kind).key;
        assert_eq!(answer(&forged, epoch, &container), "unknownIdentity");
    })
    .settings(
        hegel::Settings::new()
            .test_cases(200)
            .derandomize(true)
            .database(None),
    )
    .run();
}
