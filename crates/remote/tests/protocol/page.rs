use remote::page::{Answered, Inbox, PageAnswer, PageRequest, INBOX_PAGES, PAGE_BATCH};
use remote::push::RuntimeWireIdentity;
use remote::sync::Value;
use serde_json::{json, Value as JsonValue};

fn runtime() -> RuntimeWireIdentity {
    RuntimeWireIdentity {
        schema_hash: "schema-1".to_owned(),
        module_graph_hash: "modules-1".to_owned(),
        contract_id: storage::CURRENT_WIRE_CONTRACT_ID.to_owned(),
    }
}

fn value(json: JsonValue) -> Value {
    Value::try_from(json).unwrap()
}

fn pages<T>(answered: Answered<T>) -> T {
    match answered {
        Answered::Pages(pages) => pages,
        Answered::Rebase(epoch) => panic!("answered a rebase to {epoch}"),
    }
}

#[test]
fn an_inbox_lists_at_most_its_bound_and_nothing_else() {
    let ids = (0..INBOX_PAGES)
        .map(|id| format!("p{id}"))
        .collect::<Vec<_>>();
    assert_eq!(
        pages(Inbox::decode(value(json!({ "pageIds": ids }))).unwrap()).page_ids,
        ids
    );
    let over = (0..=INBOX_PAGES)
        .map(|id| format!("p{id}"))
        .collect::<Vec<_>>();
    assert!(Inbox::decode(value(json!({ "pageIds": over }))).is_err());
    assert!(Inbox::decode(value(json!({ "pageIds": [], "more": true }))).is_err());
    assert!(Inbox::decode(value(json!({}))).is_err());
    assert!(Inbox::decode(value(json!({ "pageIds": ["p1", 2] }))).is_err());
}

#[test]
fn the_inbox_request_names_its_replica_epoch_and_runtime() {
    let args = Inbox::args(&runtime(), "01", 3).unwrap();
    assert_eq!(
        JsonValue::from(Value::Object(args)),
        json!({ "request": {
            "kind": "inbox",
            "replicaId": "01",
            "epoch": 3.0,
            "runtime": {
                "schemaHash": "schema-1",
                "moduleGraphHash": "modules-1",
                "contractId": storage::CURRENT_WIRE_CONTRACT_ID,
            },
        } })
    );
}

#[test]
fn a_rerun_takes_at_most_one_batch_of_pages() {
    let ids = |count: usize| (0..count).map(|id| format!("p{id}")).collect::<Vec<_>>();
    let rerun = |count| PageRequest::Rerun {
        page_ids: ids(count),
    };
    let args = rerun(PAGE_BATCH).args(&runtime(), "01", 0).unwrap();
    let request = &JsonValue::from(Value::Object(args))["request"];
    assert_eq!(request["kind"], "rerun");
    assert_eq!(request["pageIds"], json!(ids(PAGE_BATCH)));
    assert!(rerun(PAGE_BATCH + 1).args(&runtime(), "01", 0).is_err());
}

#[test]
fn every_page_answer_decodes_to_its_kind() {
    let answers = pages(
        PageAnswer::decode(value(json!({ "pages": [
        {
            "pageId": "a",
            "members": [{ "table": "t", "rowId": "r1" }],
            "changes": [],
            "merge": [],
            "removed": [{ "table": "t", "rowId": "r0" }],
            "continueCursor": null,
        },
        { "pageId": "b", "pending": true },
        { "pageId": "c", "closed": true },
        { "pageId": "d", "refused": "not a member", "removed": [] },
    ] })))
        .unwrap(),
    );
    let ids = answers.iter().map(PageAnswer::page_id).collect::<Vec<_>>();
    assert_eq!(ids, ["a", "b", "c", "d"]);
    assert!(
        matches!(&answers[0], PageAnswer::Rows { removed, continue_cursor: None, .. } if removed.len() == 1)
    );
    assert!(matches!(answers[1], PageAnswer::Pending { .. }));
    assert!(matches!(answers[2], PageAnswer::Closed { .. }));
    assert!(
        matches!(&answers[3], PageAnswer::Refused { refused, .. } if refused == "not a member")
    );
}

#[test]
fn a_malformed_page_answer_is_refused() {
    for page in [
        json!({ "pending": true }),
        json!({ "pageId": "a", "pending": true, "members": [] }),
        json!({ "pageId": "a", "refused": "no", "removed": [], "members": [] }),
        json!({ "pageId": "a", "members": [], "changes": [], "merge": [], "removed": [] }),
        json!({ "pageId": "a", "members": [], "changes": [], "merge": [], "removed": [], "continueCursor": null, "extra": 1 }),
    ] {
        assert!(
            PageAnswer::decode(value(json!({ "pages": [page] }))).is_err(),
            "{page}"
        );
    }
}

#[test]
fn a_replica_behind_the_epoch_is_answered_a_rebase_by_the_inbox_and_the_page_endpoint() {
    let rebase = json!({ "code": "EMBEDDED_REBASE", "epoch": 7.0 });
    assert_eq!(
        Inbox::decode(value(rebase.clone())).unwrap(),
        Answered::Rebase(7)
    );
    assert_eq!(
        PageAnswer::decode(value(rebase)).unwrap(),
        Answered::Rebase(7)
    );
    for malformed in [
        json!({ "code": "EMBEDDED_REBASE" }),
        json!({ "code": "EMBEDDED_REBASE", "epoch": 0.5 }),
        json!({ "code": "EMBEDDED_REBASE", "epoch": 1.0, "pages": [] }),
    ] {
        assert!(
            Inbox::decode(value(malformed.clone())).is_err(),
            "{malformed}"
        );
        assert!(
            PageAnswer::decode(value(malformed.clone())).is_err(),
            "{malformed}"
        );
    }
}

#[test]
fn a_removal_names_the_replica_it_removes_not_the_one_asking() {
    let args = PageRequest::Remove {
        replica_id: "02".to_owned(),
    }
    .args(&runtime(), "01", 3)
    .unwrap();
    let request = &JsonValue::from(Value::Object(args))["request"];
    assert_eq!(request["kind"], "remove");
    assert_eq!(request["replicaId"], "02");
}
