use std::collections::{BTreeMap, BTreeSet};

use hegel::generators as gs;
use serde_json::{json, Value as JsonValue};

use remote::sync::{
    AuthenticationToken, ClientMessage, FunctionResult, QuerySetModification, ServerMessage,
    StateModification, StateVersion, SubscriberId, SyncClient, Timestamp, UdfPath, Value,
};

fn settings() -> hegel::Settings {
    hegel::Settings::new()
        .test_cases(200)
        .derandomize(true)
        .database(None)
}

fn value(tc: &hegel::TestCase, depth: u32) -> Value {
    let kinds = if depth == 0 { 6 } else { 8 };
    match tc.draw(gs::integers::<u64>().max_value(kinds - 1)) {
        0 => Value::Null,
        1 => Value::Int64(tc.draw(gs::integers::<i64>())),
        2 => Value::Float64(tc.draw(gs::floats::<f64>())),
        3 => Value::Boolean(tc.draw(gs::booleans())),
        4 => Value::String(tc.draw(gs::text().max_size(8))),
        5 => Value::Bytes(tc.draw(gs::binary().max_size(8))),
        6 => {
            let count = tc.draw(gs::integers::<usize>().max_value(3));
            Value::Array((0..count).map(|_| value(tc, depth - 1)).collect())
        }
        _ => {
            let count = tc.draw(gs::integers::<usize>().max_value(3));
            Value::Object(
                (0..count)
                    .map(|_| (tc.draw(gs::text().max_size(6)), value(tc, depth - 1)))
                    .collect(),
            )
        }
    }
}

/// The deployment's view of one connection: the query set and identity it holds, and the
/// version chains every message it reads must extend.
#[derive(Default)]
struct Deployment {
    query_set_version: u32,
    identity_version: u32,
    queries: BTreeMap<u32, (String, String)>,
    mutations: Vec<u32>,
}

impl Deployment {
    fn read(&mut self, message: ClientMessage) {
        match message {
            ClientMessage::ModifyQuerySet {
                base_version,
                new_version,
                modifications,
            } => {
                assert_eq!(
                    base_version, self.query_set_version,
                    "query-set base version"
                );
                assert!(new_version > base_version, "query-set version must advance");
                self.query_set_version = new_version;
                for modification in modifications {
                    match modification {
                        QuerySetModification::Add(query) => {
                            let key = (query.udf_path.canonical(), query.args.get().to_owned());
                            assert!(
                                self.queries.insert(query.query_id, key).is_none(),
                                "a query id is added once"
                            );
                        }
                        QuerySetModification::Remove { query_id } => {
                            assert!(
                                self.queries.remove(&query_id).is_some(),
                                "removes a held query"
                            );
                        }
                    }
                }
            }
            ClientMessage::Authenticate { base_version, .. } => {
                assert_eq!(base_version, self.identity_version, "identity base version");
                self.identity_version += 1;
            }
            ClientMessage::Mutation { request_id, .. } => self.mutations.push(request_id),
            ClientMessage::Connect { .. } => {
                panic!("the transport sends Connect, never the client")
            }
        }
    }
}

const PATHS: [&str; 3] = ["issues:read", "issues.js:read", "issues:list"];

/// Whatever sequence of subscriptions, mutations, identities and reconnects a session goes
/// through, and however much of its queue a dropped connection took, every message a connection
/// carries extends that connection's query-set and identity chains from zero; the query set the
/// deployment ends up holding is exactly the queries with a live subscriber, one per distinct
/// canonical function and arguments; and each unanswered mutation is carried once per
/// connection, in request order.
#[test]
fn every_connection_carries_unbroken_version_chains_and_the_live_query_set() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut client = SyncClient::new();
        let mut deployment = Deployment::default();
        let mut subscribers: Vec<SubscriberId> = Vec::new();
        let mut unanswered = BTreeSet::new();
        let steps = tc.draw(gs::integers::<usize>().max_value(24));
        for _ in 0..steps {
            match tc.draw(gs::integers::<u8>().max_value(5)) {
                0 => {
                    let path: UdfPath = tc.draw(gs::sampled_from(PATHS.to_vec())).parse().unwrap();
                    let arg = tc.draw(gs::integers::<i64>().min_value(0).max_value(1));
                    let args = BTreeMap::from([("n".to_owned(), Value::Int64(arg))]);
                    subscribers.push(client.subscribe(path, args));
                }
                1 if !subscribers.is_empty() => {
                    let index = tc.draw(gs::integers::<usize>().max_value(subscribers.len() - 1));
                    client.unsubscribe(subscribers.swap_remove(index));
                }
                2 => {
                    let (id, _) = client
                        .mutation_with_request_id("issues:write".parse().unwrap(), BTreeMap::new());
                    unanswered.insert(id);
                }
                3 => client.authenticate(AuthenticationToken::User("jwt".to_owned())),
                4 => {
                    // The connection drops after carrying part of the queue.
                    let carried = tc.draw(gs::integers::<usize>().max_value(3));
                    for _ in 0..carried {
                        if let Some(message) = client.pop_next_message() {
                            deployment.read(message);
                        }
                    }
                    deployment = Deployment::default();
                    let token = tc
                        .draw(gs::booleans())
                        .then(|| AuthenticationToken::User("jwt".to_owned()));
                    client.restart(token);
                    while let Some(message) = client.pop_next_message() {
                        deployment.read(message);
                    }
                    let resent = deployment.mutations.clone();
                    assert_eq!(resent, unanswered.iter().copied().collect::<Vec<_>>());
                }
                _ => {
                    while let Some(message) = client.pop_next_message() {
                        deployment.read(message);
                    }
                }
            }
        }
        while let Some(message) = client.pop_next_message() {
            deployment.read(message);
        }
        let live: BTreeSet<u32> = subscribers
            .iter()
            .map(|subscriber| subscriber.query())
            .collect();
        assert_eq!(
            deployment.queries.keys().copied().collect::<BTreeSet<_>>(),
            live,
            "the deployment holds exactly the queries with a live subscriber"
        );
        let distinct: BTreeSet<&(String, String)> = deployment.queries.values().collect();
        assert_eq!(
            distinct.len(),
            live.len(),
            "one query per function and arguments"
        );
    })
    .settings(settings())
    .run();
}

fn version(query_set: u32, ts: u64) -> StateVersion {
    StateVersion {
        query_set,
        identity: 0,
        ts: Timestamp::decode(ts).unwrap(),
    }
}

/// A transition applies only from the state version the previous accepted one ended at: one
/// that starts anywhere else is refused and changes no result, and each subscriber reads the
/// last value an accepted transition gave its query, while a query no longer subscribed takes
/// none.
#[test]
fn a_transition_applies_only_from_the_version_the_last_one_ended_at() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut client = SyncClient::new();
        let kept = client.subscribe("issues:read".parse().unwrap(), BTreeMap::new());
        let dropped = client.subscribe("issues:list".parse().unwrap(), BTreeMap::new());
        client.unsubscribe(dropped);
        let mut current = StateVersion::initial();
        let mut expected: Option<Value> = None;
        let steps = tc.draw(gs::integers::<usize>().min_value(1).max_value(12));
        for step in 0..steps {
            let start = if tc.draw(gs::booleans()) {
                current
            } else {
                version(
                    tc.draw(gs::integers::<u32>().max_value(3)),
                    tc.draw(gs::integers::<u64>().max_value(40)),
                )
            };
            let end = version(
                start.query_set,
                u64::from(start.ts) + 1 + tc.draw(gs::integers::<u64>().max_value(3)),
            );
            let n = Value::Int64(i64::try_from(step).unwrap());
            let modifications = vec![
                StateModification::QueryUpdated {
                    query_id: kept.query(),
                    value: n.clone(),
                    log_lines: remote::sync::LogLinesMessage::default(),
                    journal: None,
                },
                StateModification::QueryUpdated {
                    query_id: dropped.query(),
                    value: n.clone(),
                    log_lines: remote::sync::LogLinesMessage::default(),
                    journal: None,
                },
            ];
            let accepted = client
                .receive_message(ServerMessage::Transition {
                    start_version: start,
                    end_version: end,
                    modifications,
                    client_clock_skew: None,
                    server_ts: None,
                })
                .is_ok();
            assert_eq!(
                accepted,
                start == current,
                "accepted exactly from the current version"
            );
            if accepted {
                current = end;
                expected = Some(n);
            }
            assert_eq!(
                client.latest_results().get(&kept),
                expected.clone().map(FunctionResult::Value).as_ref()
            );
            assert_eq!(client.latest_results().get(&dropped), None);
        }
    })
    .settings(settings())
    .run();
}

/// Request ids are issued in order and never reused; a response settles exactly the mutation it
/// names, once, with the result it carries, and a response naming no unanswered mutation is
/// refused.
#[test]
fn a_mutation_response_settles_exactly_the_request_it_names() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut client = SyncClient::new();
        let count = tc.draw(gs::integers::<u32>().min_value(1).max_value(6));
        let mut receivers = (0..count)
            .map(|expected| {
                let (id, receiver) = client
                    .mutation_with_request_id("issues:write".parse().unwrap(), BTreeMap::new());
                assert_eq!(id, expected);
                (id, receiver)
            })
            .collect::<BTreeMap<_, _>>();
        let answers = tc.draw(gs::integers::<usize>().max_value(10));
        for _ in 0..answers {
            let id = tc.draw(gs::integers::<u32>().max_value(count));
            let result = FunctionResult::Value(value(&tc, 1));
            let answered = client
                .receive_message(ServerMessage::MutationResponse {
                    request_id: id,
                    result: result.clone(),
                    ts: None,
                    log_lines: remote::sync::LogLinesMessage::default(),
                })
                .is_ok();
            match receivers.remove(&id) {
                Some(mut receiver) => {
                    assert!(answered);
                    assert_eq!(receiver.try_recv().unwrap(), Some(result));
                }
                None => assert!(!answered, "a response to no unanswered request is refused"),
            }
        }
        for receiver in receivers.values_mut() {
            assert!(
                matches!(receiver.try_recv(), Ok(None)),
                "an unanswered mutation stays pending"
            );
        }
    })
    .settings(settings())
    .run();
}

/// A value survives the JSON the wire carries unchanged, NaN, infinities, negative zero, full
/// `i64` range and bytes included.
#[test]
fn a_value_round_trips_through_its_wire_json() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let drawn = value(&tc, 3);
        let text = JsonValue::from(drawn.clone()).to_string();
        let parsed: JsonValue = serde_json::from_str(&text).unwrap();
        assert_eq!(Value::try_from(parsed).unwrap(), drawn);
    })
    .settings(settings())
    .run();
}

/// Every message the client encodes is JSON the deployment reads back field for field, whatever
/// text its strings hold.
#[test]
fn an_encoded_client_message_reads_back_field_for_field() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let mut client = SyncClient::new();
        let token = tc.draw(gs::text().max_size(12));
        let key = tc.draw(gs::text().max_size(6));
        let arg = value(&tc, 2);
        client.authenticate(AuthenticationToken::User(token.clone()));
        let subscriber = client.subscribe(
            "issues:read".parse().unwrap(),
            BTreeMap::from([(key.clone(), arg.clone())]),
        );
        drop(client.mutation("issues:write".parse().unwrap(), BTreeMap::new()));
        let read = |client: &mut SyncClient| -> JsonValue {
            serde_json::from_str(&client.pop_next_message().unwrap().encode()).unwrap()
        };
        let authenticate = read(&mut client);
        assert_eq!(
            authenticate,
            json!({ "type": "Authenticate", "baseVersion": 0, "tokenType": "User", "value": token })
        );
        let modify = read(&mut client);
        assert_eq!(modify["type"], "ModifyQuerySet");
        assert_eq!(modify["baseVersion"], 0);
        assert_eq!(modify["newVersion"], 1);
        let add = &modify["modifications"][0];
        assert_eq!(add["type"], "Add");
        assert_eq!(add["queryId"], subscriber.query());
        assert_eq!(add["udfPath"], "issues:read");
        let args = Value::try_from(add["args"][0].clone()).unwrap();
        assert_eq!(args, Value::Object(BTreeMap::from([(key, arg)])));
        let mutation = read(&mut client);
        assert_eq!(
            mutation,
            json!({ "type": "Mutation", "requestId": 0, "udfPath": "issues:write", "args": [{}] })
        );
    })
    .settings(settings())
    .run();
}

/// A server frame decodes to the message it spells, and a refused shape is a protocol error,
/// never a panic.
#[test]
fn a_server_frame_decodes_to_the_message_it_spells() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let request_id = tc.draw(gs::integers::<u32>());
        let ts = tc.draw(gs::integers::<u64>().max_value(i64::MAX.unsigned_abs()));
        let result = value(&tc, 2);
        let encoded_ts =
            base64::Engine::encode(&base64::engine::general_purpose::STANDARD, ts.to_le_bytes());
        let frame = json!({
            "type": "MutationResponse",
            "requestId": request_id,
            "success": true,
            "result": JsonValue::from(result.clone()),
            "ts": encoded_ts,
            "logLines": [],
        });
        assert_eq!(
            ServerMessage::decode(&frame.to_string()).unwrap(),
            ServerMessage::MutationResponse {
                request_id,
                result: FunctionResult::Value(result),
                ts: Some(Timestamp::decode(ts).unwrap()),
                log_lines: remote::sync::LogLinesMessage::default(),
            }
        );
        let message = tc.draw(gs::text().max_size(8));
        let data = value(&tc, 1);
        let failed = json!({
            "type": "MutationResponse",
            "requestId": request_id,
            "success": false,
            "result": message,
            "errorData": JsonValue::from(data.clone()),
            "logLines": [],
        });
        assert!(matches!(
            ServerMessage::decode(&failed.to_string()).unwrap(),
            ServerMessage::MutationResponse {
                result: FunctionResult::ConvexError(error),
                ..
            } if error.message == message && error.data == data
        ));
        let mut broken = frame;
        let field = tc.draw(gs::sampled_from(vec![
            "requestId",
            "success",
            "result",
            "type",
        ]));
        broken.as_object_mut().unwrap().remove(field);
        assert!(ServerMessage::decode(&broken.to_string()).is_err());
    })
    .settings(settings())
    .run();
}

/// A frame whose result nests `depth` containers, each an array or a one-key object as drawn;
/// built without recursion, so the test itself holds any depth.
fn deep_frame(tc: &hegel::TestCase, depth: usize) -> String {
    let objects: Vec<bool> = (0..depth).map(|_| tc.draw(gs::booleans())).collect();
    let mut text =
        String::from(r#"{"type":"MutationResponse","requestId":1,"success":true,"result":"#);
    for object in &objects {
        text.push_str(if *object { r#"{"k":"# } else { "[" });
    }
    text.push_str("null");
    for object in objects.iter().rev() {
        text.push(if *object { '}' } else { ']' });
    }
    text.push_str(r#","ts":"AAAAAAAAAAA=","logLines":[]}"#);
    text
}

/// A server frame nesting a value past the depth the store reads back is a protocol error, near
/// the bound and far past it alike, never a stack overflow; one within it decodes.
#[test]
fn a_server_value_nested_past_the_depth_bound_is_a_protocol_error() {
    hegel::Hegel::new(|tc: hegel::TestCase| {
        let depth = if tc.draw(gs::booleans()) {
            tc.draw(gs::integers::<usize>().max_value(2 * value::MAX_DEPTH + 2))
        } else {
            tc.draw(
                gs::integers::<usize>()
                    .min_value(2 * value::MAX_DEPTH)
                    .max_value(200_000),
            )
        };
        let decoded = ServerMessage::decode(&deep_frame(&tc, depth));
        if depth <= value::MAX_DEPTH {
            assert!(matches!(
                decoded,
                Ok(ServerMessage::MutationResponse {
                    result: FunctionResult::Value(_),
                    ..
                })
            ));
        } else {
            assert!(matches!(decoded, Err(remote::RemoteError::Protocol(_))));
        }
    })
    .settings(settings())
    .run();
}
