//! `layouts <path>`: every frozen vector the sealer rows hold (docs/spec/fields/sealed.yaml,
//! Frozen), a line each: its layout, its bytes, and what this port reads of them, spelled as the
//! TypeScript port's generated types name it (`packages/embedded/src/lib/sealed.ts`). The
//! deployment's component reads every entry, wrap and sender record through that port, so
//! `walker layouts <path>` (`packages/embedded/bench/walker/layouts.ts`) reads each line again
//! through it: two ports of one frozen layout read the same bytes as the same value.

use std::process::ExitCode;

use seal::layout::{Anchor, Body, Entry, Header, Member, Name, Named, Op, Public, Sender, Wrap};
use serde_json::{Map, Value as Json, json};
use value::{Hex, Reader};

use super::{frozen, ops};

/// Each vector's layout, its name and its frozen bytes.
const VECTORS: [(&str, &str, &str); 26] = [
    ("op", "ROOT_ACCOUNT", ops::ROOT_ACCOUNT),
    ("op", "ROOT_ROW", ops::ROOT_ROW),
    ("op", "ADD_DEVICE", ops::ADD_DEVICE),
    ("op", "REMOVE_DEVICE", ops::REMOVE_DEVICE),
    ("op", "REMOVE_LINK", ops::REMOVE_LINK),
    ("op", "REMOVE_RECOVERY", ops::REMOVE_RECOVERY),
    ("op", "REMOVE_ACCOUNT", ops::REMOVE_ACCOUNT),
    ("op", "REMOVE_SEALER", ops::REMOVE_SEALER),
    ("op", "PIN", ops::PIN),
    ("op", "RESET", ops::RESET),
    ("op", "NAMED", ops::NAMED),
    ("op", "LINKED", ops::LINKED),
    ("op", "LABELED", ops::LABELED),
    ("op", "SUCCEEDS", ops::SUCCEEDS),
    ("op", "APPROVED", ops::APPROVED),
    ("op", "INVITE", ops::INVITE),
    ("op", "INVITED", ops::INVITED),
    ("op", "ANCHOR", ops::ANCHOR),
    ("entry", "ENTRY", frozen::ENTRY),
    ("entry", "KEYED", frozen::KEYED),
    ("wrap", "WRAP", frozen::WRAP),
    ("wrap", "ESCROW", ops::ESCROW),
    ("sender", "SENDER", frozen::SENDER),
    ("value", "VALUE", frozen::VALUE),
    ("row", "ROW", frozen::ROW),
    ("file", "FILE_HEADER", frozen::FILE_HEADER),
];

fn hex(bytes: &[u8]) -> Json {
    Json::String(Hex::encode(bytes))
}

fn public(public: &Public) -> Json {
    json!({ "suite": public.suite, "key": hex(&public.key) })
}

fn member(member: &Member) -> Json {
    json!({ "kind": member.kind.text(), "key": hex(&member.key) })
}

fn anchor(anchor: &Anchor) -> Json {
    json!({ "length": anchor.length, "tip": hex(&anchor.tip) })
}

fn name(name: &Name) -> Json {
    match name {
        Name::Account { user } => json!({ "kind": "account", "user": user }),
        Name::Row { table, row, keyed } => {
            json!({ "kind": "row", "table": table, "row": row, "keyed": keyed })
        }
    }
}

fn wrap(wrap: &Wrap) -> Json {
    json!({ "suite": wrap.suite, "enc": hex(&wrap.enc), "sealed": hex(&wrap.sealed) })
}

fn header(header: &Header) -> Json {
    json!({ "suite": header.suite, "generation": header.generation })
}

fn named(named: &Named) -> Json {
    json!({ "sender": hex(&named.sender), "nonce": hex(&named.nonce) })
}

/// An object of the fields that are present: the TypeScript port leaves an absent one out.
fn object(fields: Vec<(&str, Option<Json>)>) -> Json {
    let mut out = Map::new();
    for (name, value) in fields {
        if let Some(value) = value {
            out.insert(name.to_owned(), value);
        }
    }
    Json::Object(out)
}

#[expect(clippy::too_many_lines, reason = "one arm per declared variant")]
fn op(op: &Op) -> Json {
    let tagged = |tag: &str, mut fields: Vec<(&'static str, Option<Json>)>| {
        fields.push(("op", Some(Json::String(tag.to_owned()))));
        object(fields)
    };
    match op {
        Op::Root {
            name: named,
            member: seat,
            public: key,
        } => tagged(
            "root",
            vec![
                ("name", Some(name(named))),
                ("member", Some(member(seat))),
                ("public", key.as_ref().map(public)),
            ],
        ),
        Op::Add {
            member: seat,
            recipient,
            via,
            public: key,
        } => tagged(
            "add",
            vec![
                ("member", Some(member(seat))),
                ("recipient", recipient.as_ref().map(|name| hex(name))),
                ("via", Some(via.iter().map(|root| hex(root)).collect())),
                ("public", key.as_ref().map(public)),
            ],
        ),
        Op::Remove { member: seat } => tagged("remove", vec![("member", Some(member(seat)))]),
        Op::Key {
            id,
            recipient,
            members,
            prev,
        } => tagged(
            "key",
            vec![
                ("id", Some(hex(id))),
                ("recipient", Some(public(recipient))),
                ("members", Some(hex(members))),
                (
                    "prev",
                    prev.as_ref().map(
                        |link| json!({ "nonce": hex(&link.nonce), "sealed": hex(&link.sealed) }),
                    ),
                ),
            ],
        ),
        Op::Pin { root } => tagged("pin", vec![("root", Some(hex(root)))]),
        Op::Reset { keep, public: key } => tagged(
            "reset",
            vec![("keep", Some(hex(keep))), ("public", Some(public(key)))],
        ),
        Op::Named { row } => tagged("named", vec![("row", Some(json!(row)))]),
        Op::Linked {
            key,
            nonce,
            sealed,
            public: published,
        } => tagged(
            "linked",
            vec![
                ("key", Some(hex(key))),
                ("nonce", Some(hex(nonce))),
                ("sealed", Some(hex(sealed))),
                ("public", Some(public(published))),
            ],
        ),
        Op::Labeled { nonce, sealed } => tagged(
            "labeled",
            vec![("nonce", Some(hex(nonce))), ("sealed", Some(hex(sealed)))],
        ),
        Op::Succeeds {
            root,
            length,
            tip,
            successions,
            generations,
        } => tagged(
            "succeeds",
            vec![
                ("root", Some(hex(root))),
                ("length", Some(json!(length))),
                ("tip", Some(hex(tip))),
                ("successions", Some(json!(successions))),
                ("generations", Some(json!(generations))),
            ],
        ),
        Op::Approved {
            member: device,
            proof,
            public: key,
        } => tagged(
            "approved",
            vec![
                ("member", Some(hex(device))),
                ("proof", Some(hex(proof))),
                ("public", Some(public(key))),
            ],
        ),
        Op::Invite { key, recipient } => tagged(
            "invite",
            vec![
                ("key", Some(hex(key))),
                ("recipient", Some(public(recipient))),
            ],
        ),
        Op::Invited {
            member: account,
            recipient,
            invite,
            proof,
            inviter,
        } => tagged(
            "invited",
            vec![
                ("member", Some(hex(account))),
                ("recipient", Some(hex(recipient))),
                ("invite", Some(hex(invite))),
                ("proof", Some(hex(proof))),
                ("inviter", Some(anchor(inviter))),
            ],
        ),
        Op::Anchor => tagged("anchor", Vec::new()),
        Op::Joined { nonce, sealed } => tagged(
            "joined",
            vec![("nonce", Some(hex(nonce))), ("sealed", Some(hex(sealed)))],
        ),
    }
}

fn body(body: &Body) -> Json {
    object(vec![
        ("suite", Some(json!(body.suite))),
        ("prev", Some(hex(&body.prev))),
        ("signer", Some(hex(&body.signer))),
        ("anchor", body.anchor.as_ref().map(anchor)),
        ("op", Some(op(&body.op))),
        ("from", body.from.as_ref().map(anchor)),
    ])
}

/// docs/spec/sync/seal.yaml, Published: the names of the publics an op carries, as this port
/// names each.
fn names(op: &Op) -> Json {
    let publics: Vec<&Public> = match op {
        Op::Key { recipient, .. } | Op::Invite { recipient, .. } => vec![recipient],
        Op::Root { public, .. } | Op::Add { public, .. } => public.iter().collect(),
        Op::Reset { public, .. } | Op::Linked { public, .. } | Op::Approved { public, .. } => {
            vec![public]
        }
        Op::Remove { .. }
        | Op::Pin { .. }
        | Op::Named { .. }
        | Op::Labeled { .. }
        | Op::Succeeds { .. }
        | Op::Invited { .. }
        | Op::Anchor
        | Op::Joined { .. } => Vec::new(),
    };
    publics
        .into_iter()
        .map(|public| hex(&seal::named(public)))
        .collect()
}

/// One vector's line: what this port reads of `frozen`, a `layout` read whole, or an envelope's
/// header before the count of its sealed bytes.
fn line(layout: &str, name: &str, frozen: &str) -> Result<Json, String> {
    let what = || format!("{name} is no {layout} this port reads");
    let undecoded = |_: value::Refusal| what();
    let unread = |_: seal::SealError| what();
    let bytes = Hex::decode(frozen).ok_or_else(|| format!("{name} is not hex"))?;
    let mut input = Reader::new(&bytes);
    let mut out = Map::new();
    let read = match layout {
        "op" => {
            let read = Op::decode(&mut input).map_err(undecoded)?;
            input.finish().map_err(undecoded)?;
            out.insert("names".to_owned(), names(&read));
            op(&read)
        }
        "entry" => {
            let read = seal::read(&bytes, Entry::decode).map_err(unread)?;
            out.insert("names".to_owned(), names(&read.body.op));
            out.insert("digest".to_owned(), hex(&read.digest().map_err(unread)?));
            json!({ "body": body(&read.body), "signature": hex(&read.signature) })
        }
        "wrap" => wrap(&seal::read(&bytes, Wrap::decode).map_err(unread)?),
        "sender" => {
            let read: Sender = seal::read(&bytes, Sender::decode).map_err(unread)?;
            json!({
                "wrap": wrap(&read.wrap),
                "signer": hex(&read.signer),
                "writer": hex(&read.writer),
                "signature": hex(&read.signature),
            })
        }
        _ => {
            let leading = Header::decode(&mut input).map_err(undecoded)?;
            let sender = if layout == "row" {
                None
            } else {
                Some(named(&Named::decode(&mut input).map_err(undecoded)?))
            };
            object(vec![
                ("header", Some(header(&leading))),
                ("named", sender),
                ("sealed", Some(json!(bytes.len() - input.at()))),
            ])
        }
    };
    if layout != "op" {
        let suite = seal::Suite::leading(&bytes).map_err(unread)?;
        out.insert("suite".to_owned(), json!(suite.number()));
    }
    out.insert("layout".to_owned(), json!(layout));
    out.insert("name".to_owned(), json!(name));
    out.insert("bytes".to_owned(), json!(frozen));
    out.insert("read".to_owned(), read);
    Ok(Json::Object(out))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(path) = args.first() else {
        eprintln!("usage: bench-core scale layouts <path>");
        return ExitCode::FAILURE;
    };
    let mut lines = String::new();
    for (layout, name, frozen) in VECTORS {
        match line(layout, name, frozen) {
            Ok(line) => {
                lines.push_str(&line.to_string());
                lines.push('\n');
            }
            Err(error) => {
                eprintln!("layouts: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    if let Err(error) = std::fs::write(path, lines) {
        eprintln!("layouts: {path}: {error}");
        return ExitCode::FAILURE;
    }
    println!(
        "gate {}",
        serde_json::json!({
            "gate": format!("frozen layouts: {} vectors read by this port and written for the TypeScript port", VECTORS.len()),
            "pass": true,
        })
    );
    ExitCode::SUCCESS
}
