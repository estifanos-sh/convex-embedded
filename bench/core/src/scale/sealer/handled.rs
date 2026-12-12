//! `handled <pack> <dir>`: the two handler writes that take a user out of an audience, a
//! membership row's delete and its move to another user, each run through a core over the bench
//! pack against a store that holds the first member's account log stopped at an undeclared suite,
//! and against one that holds no stop (docs/spec/sync/keys.yaml, Generation, Split). The device is
//! offline throughout: the stop is the store's, kept, and no answer delivers it.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use storage::{KeyringStop, Membership, RemoteMember, RemotePageWrite};
use value::{Object, Value};

use super::super::device::{Driven, remote_options, request};
use super::super::driver::base64;
use super::{MEMBERS, TABLE, copied, delivered};

const USERS: [&str; 3] = ["owner", "member0", "member1"];

/// A token Convex's client would hand the core for `subject`, unsigned: the device is never
/// online to have it checked.
fn token(subject: &str) -> String {
    let payload = base64(format!(r#"{{"iss":"https://i","sub":"{subject}|s1"}}"#).as_bytes())
        .replace('+', "-")
        .replace('/', "_");
    format!("e30.{}.c2ln", payload.trim_end_matches('='))
}

/// The write a session makes: the delete of `user`'s membership row, or the move of the third
/// membership row, `member1`'s, to `user`.
#[derive(Clone, Copy)]
enum Write {
    Remove(&'static str),
    Move(&'static str),
}

struct Device {
    driven: Driven,
    token: String,
    seed: Vec<u8>,
    slot: Option<String>,
}

impl Device {
    /// Hands the core `inputs` and answers what it asks of its host until it asks nothing: the
    /// first slot it names with the owner's seed, every other empty, and its token.
    fn drive(&mut self, mut inputs: Vec<CoreInput<'static>>) -> Result<(), String> {
        for _ in 0..1_000 {
            self.driven.drive(std::mem::take(&mut inputs))?;
            if self
                .driven
                .wire
                .drain(..)
                .any(|effect| matches!(effect, CoreEffect::Connect { .. }))
            {
                return Err("a device that dialed offline".to_owned());
            }
            let peered = self
                .driven
                .peered
                .as_mut()
                .map_or_else(Vec::new, std::mem::take);
            for effect in peered {
                match effect {
                    CoreEffect::Slot { op, name, .. } => {
                        let first = self.slot.get_or_insert_with(|| name.clone()) == &name;
                        inputs.push(CoreInput::Slotted {
                            op,
                            secret: first.then(|| self.seed.clone()),
                            failure: None,
                        });
                    }
                    CoreEffect::Fill { op, .. } => {
                        inputs.push(CoreInput::Filled { op, failure: None });
                    }
                    CoreEffect::Mark { op, .. } => {
                        inputs.push(CoreInput::Marked { op, failure: None });
                    }
                    _ => {}
                }
            }
            let heard = self
                .driven
                .heard
                .as_mut()
                .map_or_else(Vec::new, std::mem::take);
            for effect in heard {
                if let CoreEffect::Auth { op, .. } = effect {
                    inputs.push(CoreInput::Token {
                        op,
                        token: Some(self.token.clone()),
                        failure: None,
                    });
                }
            }
            if inputs.is_empty() {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
    }

    fn call(
        &mut self,
        kind: CallKind,
        name: &str,
        args: &[(&str, &str)],
    ) -> Result<CoreAnswer, String> {
        let mut object = Object::new();
        for (key, text) in args {
            object.insert(*key, Value::String((*text).to_owned()));
        }
        let call = self.driven.next_call();
        self.drive(vec![CoreInput::Call {
            call,
            request: request(kind, name, &Value::Object(object)),
        }])?;
        self.driven
            .settled(call)
            .ok_or_else(|| format!("{name} never settled"))
    }

    /// Signs the device in under its token and starts it offline.
    fn start(&mut self, options: binding::RemoteOptions) -> Result<(), String> {
        self.drive(vec![CoreInput::Jobs { local: true }])?;
        let arrive = self.driven.next_call();
        self.drive(vec![
            CoreInput::Observe {
                peers: false,
                keys: true,
                spans: false,
            },
            CoreInput::Arrive {
                call: arrive,
                hosted: true,
            },
        ])?;
        let Some(CoreAnswer::Provider { provider }) = self.driven.settled(arrive) else {
            return Err("arrive numbered no provider".to_owned());
        };
        let call = self.driven.next_call();
        self.drive(vec![CoreInput::Auth {
            call,
            provider,
            source: true,
            fresh: true,
        }])?;
        let start = self.driven.next_call();
        self.drive(vec![
            CoreInput::Network { online: false },
            CoreInput::Start {
                call: start,
                options,
            },
        ])
    }

    /// The users the vault's membership rows name, in order.
    fn members(&mut self, vault: &str) -> Result<Vec<String>, String> {
        let CoreAnswer::Returned { value } =
            self.call(CallKind::Query, "vaults:members", &[("vault", vault)])?
        else {
            return Err("a member that cannot list its vault's members".to_owned());
        };
        let Ok(Value::Array(rows)) = Value::decode(&value) else {
            return Err("members answered no list".to_owned());
        };
        let mut users: Vec<String> = rows
            .iter()
            .filter_map(|row| row.get("user").and_then(Value::as_str).map(str::to_owned))
            .collect();
        users.sort();
        Ok(users)
    }
}

/// The page a deployment delivered the owner: the vault and its three membership rows, one a user.
fn page(vault_id: &str, rows: &[String]) -> RemotePageWrite {
    let mut delivered_rows = vec![delivered(TABLE, vault_id, &[("run", "handled")])];
    for (row, user) in rows.iter().zip(USERS) {
        delivered_rows.push(delivered(
            MEMBERS,
            row,
            &[("vault", vault_id), ("user", user)],
        ));
    }
    RemotePageWrite {
        withheld: Vec::new(),
        subscription: "members".to_owned(),
        members: Membership::Whole(
            delivered_rows
                .iter()
                .map(|row| RemoteMember {
                    table: row.table.clone(),
                    server_document_id: row.server_document_id.clone(),
                })
                .collect(),
        ),
        projections: delivered_rows,
        holdings: Vec::new(),
        files: Vec::new(),
        received_time: 1,
        results: Vec::new(),
        kept: false,
        stands: false,
        observed: None,
        read_at: None,
        tails: Vec::new(),
        landed: Vec::new(),
    }
}

/// What a store that holds a member's account log stopped at an undeclared suite answers a write
/// that would re-key the audience to that member (docs/spec/sync/keys.yaml, Generation).
const REFUSED: &str = "EMBEDDED_SEALED unsuited";

/// One session's gate: its store's name, whether the first member's account log is kept stopped,
/// its write, and what holds after it: the write's answer and the users the membership rows name.
struct Case {
    gate: &'static str,
    name: &'static str,
    stopped: bool,
    write: Write,
    answer: &'static str,
    members: &'static [&'static str],
}

/// One session of the owner's device: a store prepared with the vault, its three membership rows
/// and the keyrings the owner holds, the first member's account log kept stopped at suite 3 with
/// `stopped`; signed in and started offline; then `write`. What the write answered, `returned` or
/// its code and reason, and the users the membership rows name after it.
fn session(
    pack: &str,
    dir: &Path,
    stopped: bool,
    write: Write,
) -> Result<(String, Vec<String>), String> {
    let vault_id = super::super::store::numbered_id(210, 0);
    let rows: Vec<String> = (1..4)
        .map(|n| super::super::store::numbered_id(211, n))
        .collect();
    let vault = super::attacks::vault([85; 32], &vault_id, 2)?;
    let mut held = copied(&vault.held);
    if stopped {
        let other = vault.others.first().ok_or("an audience of no members")?;
        let root = other.root().map_err(super::fail)?;
        let (tip, _) = super::carried::tip(&held, &root)?;
        held.stops.push(KeyringStop {
            root,
            tip: Some(tip),
            suite: 3,
        });
    }
    let mut identity = Object::new();
    identity.insert(
        "tokenIdentifier",
        Value::String("https://i|owner|s1".to_owned()),
    );
    identity.insert("issuer", Value::String("https://i".to_owned()));
    identity.insert("subject", Value::String("owner|s1".to_owned()));
    let identity = Value::Object(identity);
    let prepare = |store: &storage::EmbeddedStore| {
        store
            .identity()
            .write("bench", Some(&identity), Some("owner"))?;
        store.keyrings().keep("bench", &held)?;
        store.remote().page().write(page(&vault_id, &rows))?;
        Ok(())
    };
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &prepare)?;
    driven.peered = Some(Vec::new());
    driven.heard = Some(Vec::new());
    let options = remote_options(&root)?;
    if let Some(failure) = driven.install(root, None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let mut device = Device {
        driven,
        token: token("owner"),
        seed: vault.owner.seed.to_vec(),
        slot: None,
    };
    device.start(options)?;
    let listed = device.members(&vault_id)?;
    if listed != ["member0", "member1", "owner"] {
        return Err(format!(
            "a prepared store that lists other members: {}",
            listed.join(", ")
        ));
    }
    let answer = match write {
        Write::Remove(user) => device.call(
            CallKind::Mutation,
            "vaults:remove",
            &[("vault", &vault_id), ("user", user)],
        )?,
        Write::Move(user) => {
            let member = rows.last().ok_or("a vault of no membership rows")?;
            device.call(
                CallKind::Mutation,
                "vaults:hand",
                &[("member", member), ("user", user)],
            )?
        }
    };
    let answered = match answer {
        CoreAnswer::Returned { .. } => "returned".to_owned(),
        CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => format!(
            "{} {}",
            failure.code.as_deref().unwrap_or("uncoded"),
            failure.refusal.as_deref().unwrap_or("unreasoned"),
        ),
        _ => "another answer".to_owned(),
    };
    Ok((answered, device.members(&vault_id)?))
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let (Some(pack), Some(dir)) = (args.first(), args.get(1)) else {
        eprintln!("usage: bench-core scale handled <pack> <dir>");
        return ExitCode::FAILURE;
    };
    let dir = Path::new(dir);
    let cases = [
        Case {
            gate: "a membership delete beside members no account log stopped is admitted",
            name: "unstopped-delete",
            stopped: false,
            write: Write::Remove("member1"),
            answer: "returned",
            members: &["member0", "owner"],
        },
        Case {
            gate: "a membership delete beside a member whose kept account log stopped at an undeclared suite is refused unsuited, the row standing",
            name: "stopped-delete",
            stopped: true,
            write: Write::Remove("member1"),
            answer: REFUSED,
            members: &["member0", "member1", "owner"],
        },
        Case {
            gate: "the delete of the membership whose kept account log stopped at an undeclared suite is admitted",
            name: "stopped-own-delete",
            stopped: true,
            write: Write::Remove("member0"),
            answer: "returned",
            members: &["member1", "owner"],
        },
        Case {
            gate: "a membership moved to another user beside members no account log stopped is admitted",
            name: "unstopped-move",
            stopped: false,
            write: Write::Move("member2"),
            answer: "returned",
            members: &["member0", "member2", "owner"],
        },
        Case {
            gate: "a membership moved to another user beside a member whose kept account log stopped at an undeclared suite is refused unsuited, the row standing",
            name: "stopped-move",
            stopped: true,
            write: Write::Move("member2"),
            answer: REFUSED,
            members: &["member0", "member1", "owner"],
        },
    ];
    let mut pass = true;
    for Case {
        gate,
        name,
        stopped,
        write,
        answer,
        members,
    } in cases
    {
        let (answered, users) = match session(pack, &dir.join(name), stopped, write) {
            Ok(outcome) => outcome,
            Err(error) => {
                eprintln!("handled {name}: {error}");
                return ExitCode::FAILURE;
            }
        };
        let held = answered == answer && users == members;
        pass &= held;
        println!(
            "handled {name}: answered {answered}; members {}",
            users.join(", ")
        );
        println!("gate {}", serde_json::json!({ "gate": gate, "pass": held }));
    }
    if pass {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
