//! The titled deployment: copies, mints, rejects and clears.

use super::super::device::{Driven, request};
use bench_driver::scale::driver::TRACE;
use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use value::Value;

use super::{answered, object, started};

pub(super) const CAP: &str = "00112233445566778899aabbccddeeff";

/// A deployment of `titles`: a run `r` of `present` rows, and one row it names in no run, which a
/// `titles:refs` read of every present row by id and of that row whole is answered over.
pub(super) struct Titled {
    pub(in super::super) present: u32,
    pub(in super::super) version: u64,
    pub(in super::super) seen: u64,
    pub(in super::super) socket: u32,
    pub(in super::super) query_set: u64,
    pub(in super::super) served: super::super::driver::Served,
    pub(in super::super) refs: Vec<u64>,
    pub(in super::super) windows: Vec<u64>,
    pub(in super::super) window: Option<serde_json::Value>,
    pub(in super::super) edited: BTreeMap<u32, String>,
    pub(in super::super) landed: u32,
    pub(in super::super) skipped: Option<u32>,
    /// Each `titles:edit` push is answered `merge`, its held record applied, for a settle to flip.
    pub(in super::super) flipping: bool,
    /// The next `titles:edit` push is answered `reclaimed`: a copy of the store pushed under its
    /// replica (docs/spec/sync/reclaim.yaml, Refused).
    pub(in super::super) reclaiming: bool,
    /// The writer the first `titles:edit` push went under, whose markers a settle flips.
    pub(in super::super) flipped: Option<String>,
    /// The device's `markers` reads, each with the writer it asks of.
    pub(in super::super) markers: Vec<(u64, String)>,
    /// The next push holding a `titles:edit` runs, and its answer is lost on the wire.
    pub(in super::super) withholding: bool,
    /// Each `titles:edit` record the deployment ran, by its replica and mutation id: a resend under
    /// one replica is answered from its receipt, under another it runs again.
    pub(in super::super) ran: BTreeSet<(String, String)>,
    /// The `titles:window` opens the device sent, and the bytes of each answer.
    pub(in super::super) opened: usize,
    pub(in super::super) opens: Vec<usize>,
    /// The identity key and identity the identity read answers, signed out when none.
    pub(in super::super) signed: Option<(&'static str, &'static str)>,
    /// Each writer a `titles:edit` push's held records went under.
    pub(in super::super) writers: BTreeSet<String>,
    /// The first counter of each writer's held records a `merge` answer left unfolded in the log
    /// until a settle flips them, which a `status` read of the writer answers.
    pub(in super::super) unfolded: BTreeMap<String, i64>,
}

impl Titled {
    /// Whether the device reads the markers of a writer other than the one the flip settles,
    /// as one a reclaim rotated from does, refused where that is not `rotated`.
    pub(super) fn retired(&self, rotated: bool) -> Result<(), String> {
        let fresh = self
            .markers
            .iter()
            .any(|(_, writer)| self.flipped.as_ref() != Some(writer));
        if rotated == fresh {
            return Ok(());
        }
        Err(format!(
            "stand: the device reads markers of {} writers after the reclaim",
            self.markers.len()
        ))
    }

    pub(super) fn new(present: u32) -> Self {
        Self {
            present,
            version: 0,
            seen: 0,
            socket: 0,
            query_set: 0,
            served: super::super::driver::Served::default(),
            refs: Vec::new(),
            windows: Vec::new(),
            window: None,
            edited: BTreeMap::new(),
            landed: 0,
            skipped: None,
            flipping: false,
            reclaiming: false,
            flipped: None,
            markers: Vec::new(),
            withholding: false,
            ran: BTreeSet::new(),
            opened: 0,
            opens: Vec::new(),
            signed: None,
            writers: BTreeSet::new(),
            unfolded: BTreeMap::new(),
        }
    }

    pub(super) fn id(at: u32) -> String {
        super::super::store::convex_id(usize::try_from(at).unwrap_or(usize::MAX))
    }

    pub(super) fn row(&self, at: u32) -> String {
        let title = self.edited.get(&at).cloned().unwrap_or_else(|| {
            if at == self.present {
                "s".to_owned()
            } else {
                format!("t{at}")
            }
        });
        format!(
            r#"{{"table":"titles","rowId":"{}","fields":{{"_creationTime":{at},"run":"r","n":{at},"title":"{title}"}},"caps":[{{"field":"title","cap":"{CAP}","upTo":0}}]}}"#,
            Self::id(at)
        )
    }

    pub(super) fn window(&self, request: &serde_json::Value) -> String {
        let args = &request["args"];
        let (lo, hi) = (
            args["lo"].as_f64().unwrap_or(0.0),
            args["hi"].as_f64().unwrap_or(0.0),
        );
        let rows: Vec<u32> = (0..self.present)
            .filter(|at| (lo..hi).contains(&f64::from(*at)) && self.skipped != Some(*at))
            .collect();
        let unreturned = Self::id(self.present + 1);
        let mut members: Vec<String> = rows
            .iter()
            .map(|at| format!(r#"{{"table":"titles","rowId":"{}"}}"#, Self::id(*at)))
            .collect();
        members.push(format!(r#"{{"table":"titles","rowId":"{unreturned}"}}"#));
        let mut changes: Vec<String> = rows.iter().map(|at| self.row(*at)).collect();
        changes.push(format!(r#""titles|{unreturned}""#));
        let spliced: Vec<String> = rows
            .iter()
            .enumerate()
            .map(|(index, at)| {
                format!(
                    r#"{{"path":"/{index}","table":"titles","rowId":"{}"}}"#,
                    Self::id(*at)
                )
            })
            .collect();
        format!(
            r#"{{"pages":[{{"members":[[{}]],"changes":[[{}]],"files":[],"withheld":true,"result":[{}],"resultRows":[{}],"resultHash":"w{}"}}],"spans":[{{"at":0,"query":"titles:window"}}]}}"#,
            members.join(","),
            changes.join(","),
            vec!["null"; rows.len()].join(","),
            spliced.join(","),
            self.skipped.map_or_default(|at| at + 1)
        )
    }

    pub(super) fn refs(&self) -> String {
        let absent = self.present;
        let mut members: Vec<String> = (0..self.present)
            .map(|at| format!(r#"{{"table":"titles","rowId":"{}"}}"#, Self::id(at)))
            .collect();
        members.push(format!(
            r#"{{"table":"titles","rowId":"{}"}}"#,
            Self::id(absent)
        ));
        let mut changes: Vec<String> = (0..self.present)
            .map(|at| format!(r#""titles|{}""#, Self::id(at)))
            .collect();
        changes.push(self.row(absent));
        let ns: Vec<String> = (0..self.present).map(|at| at.to_string()).collect();
        format!(
            r#"{{"pages":[{{"members":[[{}]],"changes":[[{}]],"files":[],"withheld":true,"result":{{"ns":[{}],"shown":null}},"resultRows":[{{"path":"/shown","table":"titles","rowId":"{}"}}],"resultHash":"refs:{}"}}],"spans":[{{"at":0,"query":"titles:refs"}}]}}"#,
            members.join(","),
            changes.join(","),
            ns.join(","),
            Self::id(absent),
            self.landed
        )
    }

    pub(super) fn reply(&mut self, message: &str) -> Result<Option<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        if frame["type"].as_str() == Some("Mutation") {
            return Ok(self.mutated(&frame));
        }
        if frame["type"].as_str() != Some("ModifyQuerySet") {
            return Ok(None);
        }
        let new = frame["newVersion"].as_u64().unwrap_or(0);
        self.query_set = new;
        let mut updates = Vec::new();
        for add in frame["modifications"].as_array().into_iter().flatten() {
            let query = add["queryId"].as_u64().unwrap_or(0);
            if add["type"] == "Remove" {
                self.markers.retain(|(open, _)| *open != query);
                self.windows.retain(|open| *open != query);
                self.refs.retain(|open| *open != query);
                self.served.remove(query);
            }
            if add["type"] != "Add" {
                continue;
            }
            let request = &add["args"][0]["request"];
            let value = match (request["kind"].as_str(), request["functionName"].as_str()) {
                (Some("open"), Some("titles:window")) => {
                    self.opened += 1;
                    self.windows.push(query);
                    self.window = Some(request.clone());
                    let answer = self.window(request);
                    self.opens.push(answer.len());
                    answer
                }
                (Some("identity"), _) => {
                    let (key, identity) = self.signed.unwrap_or(("", "null"));
                    format!(
                        r#"{{"contractId":"{}","identityKey":"{key}","identity":{identity},"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
                        storage::CURRENT_WIRE_CONTRACT_ID
                    )
                }
                (Some("markers"), _) => {
                    let writer = request["writer"].as_str().unwrap_or_default();
                    self.markers.push((query, writer.to_owned()));
                    r#"{"markers":[]}"#.to_owned()
                }
                // No title's log holds a write: an edit of one compiles on its row's value.
                (Some("follow"), _) => format!(
                    r#"{{"follow":[{}]}}"#,
                    request["fields"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|_| r#"{"kind":"unstarted","row":{"digest":"0"}}"#)
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                (Some("status"), _) => {
                    match self
                        .unfolded
                        .get(request["writer"].as_str().unwrap_or_default())
                    {
                        Some(counter) => format!(r#"{{"status":{{"counter":{counter}}}}}"#),
                        None => r#"{"status":null}"#.to_owned(),
                    }
                }
                (Some("open"), Some("titles:refs")) => {
                    self.refs.push(query);
                    self.refs()
                }
                _ => match self.served.answer(query, request) {
                    Some(answer) => answer?,
                    None => continue,
                },
            };
            self.served.keep(&value);
            updates.push(format!(
                r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
            ));
        }
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{new},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            frame["baseVersion"].as_u64().unwrap_or(0),
            super::super::driver::timestamp(self.seen),
            super::super::driver::timestamp(self.version + 1),
            updates.join(",")
        );
        self.version += 1;
        self.seen = self.version;
        Ok(Some(text))
    }

    /// The push of `titles:seed` inserting the absent row, answered under the id the copy names
    /// it by, or of `titles:edit` of that row, which the gates edit only at its end.
    pub(super) fn mutated(&mut self, frame: &serde_json::Value) -> Option<String> {
        let request = &frame["args"][0]["request"];
        let records = request["records"].as_array()?;
        let (at, id) = (self.present, Self::id(self.present));
        let mut answers = Vec::new();
        let mut edited = false;
        for record in records {
            let counter = record["c"].as_i64().unwrap_or(-1);
            let edit = record["n"].as_str() == Some("titles:edit");
            if edit {
                edited = true;
                if let Some(writer) = request["held"]["writer"].as_str() {
                    self.writers.insert(writer.to_owned());
                }
                self.ran.insert((
                    request["replicaId"].as_str().unwrap_or_default().to_owned(),
                    record["s"].as_str().unwrap_or_default().to_owned(),
                ));
            }
            if self.reclaiming && edit {
                self.reclaiming = false;
                answers.push(format!(
                    r#"{{"outcome":"reclaimed","readyThrough":{counter},"rows":[]}}"#
                ));
                continue;
            }
            if self.flipping && edit {
                if self.flipped.is_none() {
                    self.flipped = request["held"]["writer"].as_str().map(str::to_owned);
                }
                if let Some(writer) = request["held"]["writer"].as_str() {
                    let first = self.unfolded.entry(writer.to_owned()).or_insert(counter);
                    *first = (*first).min(counter);
                }
                answers.push(format!(
                    r#"{{"outcome":"merge","readyThrough":{counter},"stamp":{},"rows":[],"effects":{{"inserts":[],"schedules":[],"uploads":[],"revisions":[]}}}}"#,
                    counter + 1
                ));
                continue;
            }
            let inserts = match record["n"].as_str() {
                Some("titles:seed") => format!(r#"[["{id}"]]"#),
                Some("titles:edit") if record["a"]["id"].as_str() == Some(id.as_str()) => {
                    let mut title = self
                        .edited
                        .get(&at)
                        .cloned()
                        .unwrap_or_else(|| "s".to_owned());
                    title.push_str(record["a"]["text"].as_str()?);
                    self.edited.insert(at, title);
                    "[]".to_owned()
                }
                _ => return None,
            };
            let title = self.edited.get(&at).map_or("s", String::as_str);
            answers.push(format!(
                r#"{{"outcome":"none","readyThrough":{counter},"rows":[[{{"table":"titles","rowId":"{id}","fields":{{"_id":"{id}","_creationTime":{at},"run":"r","n":{at},"title":"{title}"}}}}]],"effects":{{"inserts":{inserts},"schedules":[],"uploads":[],"revisions":[]}}}}"#
            ));
        }
        if edited && self.withholding {
            self.withholding = false;
            return None;
        }
        Some(format!(
            r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192,{TRACE}}}}}"#,
            frame["requestId"].as_u64().unwrap_or(0),
            answers.join(",")
        ))
    }

    pub(super) fn answer(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.socket = socket;
                        self.seen = 0;
                        self.refs.clear();
                        self.windows.clear();
                        self.markers.clear();
                        self.served.clear();
                        replies.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { message, .. } => {
                        if let Some(text) = self.reply(&message)? {
                            replies.push(CoreInput::Frame {
                                socket: self.socket,
                                text: text.into(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            if replies.is_empty() {
                return Ok(());
            }
            driven.drive(replies)?;
        }
    }

    pub(super) fn transition(
        &mut self,
        driven: &mut Driven,
        updates: &[String],
    ) -> Result<(), String> {
        let text = format!(
            r#"{{"type":"Transition","startVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{set},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
            super::super::driver::timestamp(self.seen),
            super::super::driver::timestamp(self.version + 1),
            updates.join(","),
            set = self.query_set,
        );
        self.version += 1;
        self.seen = self.version;
        driven.drive(vec![CoreInput::Frame {
            socket: self.socket,
            text: text.into(),
        }])?;
        self.answer(driven)
    }

    pub(super) fn updated(query: u64, value: &str) -> String {
        format!(r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#)
    }

    /// Each open of the span `query` names and each `rows` read of it, answered `value`.
    pub(super) fn updates(
        &mut self,
        value: &str,
        query: &str,
        opens: &[u64],
    ) -> Result<Vec<String>, String> {
        self.served.keep(value);
        let mut updates: Vec<String> = opens
            .iter()
            .map(|open| Self::updated(*open, value))
            .collect();
        for (read, answer) in self
            .served
            .spanned(&serde_json::json!({ "at": 0, "query": query }))?
        {
            updates.push(Self::updated(read, &answer));
        }
        Ok(updates)
    }

    /// Row `at` retitled `title` in the deployment's pages: every `titles:refs` read answered
    /// again when it is the absent row, else every `titles:window` read.
    pub(super) fn retitle(
        &mut self,
        driven: &mut Driven,
        at: u32,
        title: &str,
    ) -> Result<(), String> {
        self.edited.insert(at, title.to_owned());
        if at == self.present {
            self.landed += 1;
            let value = self.refs();
            let updates = self.updates(&value, "titles:refs", &self.refs.clone())?;
            return self.transition(driven, &updates);
        }
        self.rewrite(driven)
    }

    /// A settle flips the device's first held record of row 0's title (docs/spec/fields/log.yaml,
    /// Settled): the markers read of the writer its push went under names it, and the window shows
    /// the row without it. A device holding no markers read of that writer is told nothing of the
    /// flip.
    pub(super) fn flip(&mut self, driven: &mut Driven) -> Result<(), String> {
        let field = storage::reference("titles", &Self::id(0), "title");
        if let Some(writer) = &self.flipped {
            self.unfolded.remove(writer);
        }
        let mut updates: Vec<String> = self
            .markers
            .iter()
            .filter(|(_, writer)| self.flipped.as_ref() == Some(writer))
            .map(|(markers, _)| {
                Self::updated(
                    *markers,
                    &format!(
                        r#"{{"markers":[{{"id":"m1","field":"{field}","flipped":[{{"counter":1,"code":"EMBEDDED_REJECTED"}}]}}]}}"#
                    ),
                )
            })
            .collect();
        if let Some(request) = self.window.clone() {
            let value = self.window(&request);
            updates.extend(self.updates(&value, "titles:window", &self.windows.clone())?);
        }
        self.transition(driven, &updates)
    }

    pub(super) fn rewrite(&mut self, driven: &mut Driven) -> Result<(), String> {
        let updates = match self.window.clone() {
            Some(request) => {
                let value = self.window(&request);
                self.updates(&value, "titles:window", &self.windows.clone())?
            }
            None => Vec::new(),
        };
        self.transition(driven, &updates)
    }
}

pub(super) fn ran(driven: &Driven, from: usize, subscriber: u32) -> u64 {
    let Some(watch) = driven.core.watch_of(subscriber) else {
        return 0;
    };
    let runs = driven
        .core
        .watch_causes()
        .iter()
        .skip(from)
        .filter(|(ran, _)| *ran == watch)
        .count();
    u64::try_from(runs).unwrap_or(u64::MAX)
}

pub(super) struct Copies {
    pub(in super::super) edit: u64,
    pub(in super::super) window: u64,
    pub(in super::super) landed: u64,
    pub(in super::super) shown: String,
    pub(in super::super) absent: u64,
    pub(in super::super) joined: u64,
    pub(in super::super) left: u64,
    pub(in super::super) own: u64,
}

pub(super) struct Minted {
    pub(in super::super) rekeyed: u64,
    pub(in super::super) edited: u64,
    pub(in super::super) settled: u64,
    pub(in super::super) landed: u64,
    pub(in super::super) shown: String,
}

pub(super) const REFS: u32 = 2;
pub(super) const WINDOW: u32 = 1;

/// docs/spec/queries/watches.yaml, Copied: a watch reading `count` held rows by id and one absent
/// row, answered by the deployment's copy, beside a window of the held rows answered by theirs.
pub(super) fn copied(pack: &str, dir: &Path, count: u32) -> Result<Copies, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.skipped = Some(1);
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: WINDOW,
        provider: 0,
        request: request(CallKind::Query, "titles:window", &window),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    let ids = Value::Array((0..count).map(|at| Value::String(Titled::id(at))).collect());
    let refs = object(vec![
        ("ids", ids),
        ("shown", Value::String(Titled::id(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: REFS,
        provider: 0,
        request: request(CallKind::Query, "titles:refs", &refs),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    let title = |value: Option<Value>| match value {
        Some(Value::String(title)) => title,
        _ => "nothing".to_owned(),
    };
    let edit = |driven: &mut Driven, at: u32| {
        driven.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(at))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String("e".to_owned())),
            ]),
        )
    };
    let from = driven.core.watch_causes().len();
    deployment.retitle(&mut driven, 0, "t0x")?;
    let (edited, windowed) = (ran(&driven, from, REFS), ran(&driven, from, WINDOW));
    let held = title(
        answered(&driven, WINDOW)
            .and_then(|rows| rows.as_array().and_then(|rows| rows.first().cloned()))
            .and_then(|row| row.get("title").cloned()),
    );
    let from = driven.core.watch_causes().len();
    deployment.retitle(&mut driven, count, "sx")?;
    let landed = ran(&driven, from, REFS);
    let shown = format!(
        "{} {held}",
        title(
            answered(&driven, REFS)
                .and_then(|answer| answer.get("shown").cloned())
                .and_then(|row| row.get("title").cloned())
        )
    );
    let from = driven.core.watch_causes().len();
    edit(&mut driven, count)?;
    deployment.answer(&mut driven)?;
    let absent = ran(&driven, from, REFS);
    let filed = driven.core.watch_shown_refiled();
    deployment.skipped = None;
    deployment.rewrite(&mut driven)?;
    let joined = driven.core.watch_shown_refiled() - filed;
    let filed = driven.core.watch_shown_refiled();
    deployment.skipped = Some(1);
    deployment.rewrite(&mut driven)?;
    let left = driven.core.watch_shown_refiled() - filed;
    let own = driven.core.watch_shown_refiled();
    edit(&mut driven, 0)?;
    deployment.answer(&mut driven)?;
    let own = driven.core.watch_shown_refiled() - own;
    Ok(Copies {
        edit: edited,
        window: windowed,
        landed,
        shown,
        absent,
        joined,
        left,
        own,
    })
}

/// docs/spec/queries/watches.yaml, Copied: a watch reading `count` held rows by id and an absent
/// row, answered by the copy, when this device inserts that row and its push is answered under the
/// id the copy named it by.
pub(super) fn minted(pack: &str, dir: &Path, count: u32) -> Result<Minted, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let ids = Value::Array((0..count).map(|at| Value::String(Titled::id(at))).collect());
    let refs = object(vec![
        ("ids", ids),
        ("shown", Value::String(Titled::id(count))),
    ]);
    driven.drive(vec![CoreInput::Watch {
        watch: REFS,
        provider: 0,
        request: request(CallKind::Query, "titles:refs", &refs),
        hosted: true,
    }])?;
    deployment.answer(&mut driven)?;
    let from = driven.core.watch_causes().len();
    driven.call(
        CallKind::Mutation,
        "titles:seed",
        &object(vec![
            ("run", Value::String("r".to_owned())),
            ("n", Value::Float64(f64::from(count))),
            ("title", Value::String("s".to_owned())),
        ]),
    )?;
    deployment.answer(&mut driven)?;
    let rekeyed = ran(&driven, from, REFS);
    let from = driven.core.watch_causes().len();
    driven.call(
        CallKind::Mutation,
        "titles:edit",
        &object(vec![
            ("id", Value::String(Titled::id(count))),
            ("pos", Value::Float64(99.0)),
            ("remove", Value::Float64(0.0)),
            ("text", Value::String("e".to_owned())),
        ]),
    )?;
    let edited = ran(&driven, from, REFS);
    let from = driven.core.watch_causes().len();
    deployment.answer(&mut driven)?;
    let settled = ran(&driven, from, REFS);
    let from = driven.core.watch_causes().len();
    deployment.retitle(&mut driven, count, "se")?;
    let shown = match answered(&driven, REFS)
        .and_then(|answer| answer.get("shown").cloned())
        .and_then(|row| row.get("title").cloned())
    {
        Some(Value::String(title)) => title,
        _ => "nothing".to_owned(),
    };
    Ok(Minted {
        rekeyed,
        edited,
        settled,
        landed: ran(&driven, from, REFS),
        shown,
    })
}

/// What a refused held record left: the row's title, and each `rejected` revision of the row.
pub(super) struct Rejects {
    pub(in super::super) before: String,
    pub(in super::super) shown: String,
    pub(in super::super) archived: Vec<(String, String)>,
}

/// What stands between a held record's merged push and its flip.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Between {
    Nothing,
    /// The store closes and reopens, so only what the store kept names the write's mutation.
    Reopened,
    /// A second edit of the row is pending, which the first's revision does not hold.
    Later,
    /// A second edit is answered `reclaimed`, the store rotates to a fresh writer, and then
    /// reopens: the first record waits on the retired writer's fold (docs/spec/sync/reclaim.yaml,
    /// Rotate).
    Rotated,
}

/// docs/spec/mutations/revisions.yaml, Archive: a held row of `count` this device edits, whose push
/// the deployment answers `merge` and whose held record a settle then flips (docs/spec/fields/log.yaml,
/// Settled): the row shows the deployment's title again, and the write stays as one `rejected`
/// revision holding the title as the device rendered it, whatever stands `between` the answer and
/// the flip.
pub(super) fn rejected(
    pack: &str,
    dir: &Path,
    count: u32,
    between: Between,
) -> Result<Rejects, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.flipping = true;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    let watched = |driven: &mut Driven| {
        driven.drive(vec![CoreInput::Watch {
            watch: WINDOW,
            provider: 0,
            request: request(CallKind::Query, "titles:window", &window),
            hosted: true,
        }])
    };
    watched(&mut driven)?;
    deployment.answer(&mut driven)?;
    let edit = |driven: &mut Driven, text: &str| {
        driven.call(
            CallKind::Mutation,
            "titles:edit",
            &object(vec![
                ("id", Value::String(Titled::id(0))),
                ("pos", Value::Float64(99.0)),
                ("remove", Value::Float64(0.0)),
                ("text", Value::String(text.to_owned())),
            ]),
        )
    };
    edit(&mut driven, "e")?;
    deployment.answer(&mut driven)?;
    deployment.reclaiming = between == Between::Rotated;
    if matches!(between, Between::Later | Between::Rotated) {
        edit(&mut driven, "f")?;
        deployment.answer(&mut driven)?;
    }
    let first = |driven: &Driven| match answered(driven, WINDOW)
        .and_then(|rows| rows.as_array().and_then(|rows| rows.first().cloned()))
        .and_then(|row| row.get("title").cloned())
    {
        Some(Value::String(title)) => title,
        _ => "nothing".to_owned(),
    };
    let before = first(&driven);
    if matches!(between, Between::Reopened | Between::Rotated) {
        let step = driven.step;
        driven
            .core
            .close(super::super::device::now(step + 1))
            .map_err(|error| error.to_string())?;
        let slots = std::mem::take(&mut driven.slots);
        drop(driven);
        let db = dir.join("device.db").to_string_lossy().into_owned();
        driven = Driven::after(&db, true, 8, step + 2)?;
        driven.slots = slots;
        started(&mut driven, &root, true)?;
        deployment.answer(&mut driven)?;
        driven.published = Some(Vec::new());
        watched(&mut driven)?;
        deployment.answer(&mut driven)?;
    }
    deployment.retired(between == Between::Rotated)?;
    deployment.flip(&mut driven)?;
    let shown = first(&driven);
    driven.drive(vec![CoreInput::Watch {
        watch: REFS,
        provider: 0,
        request: request(
            CallKind::Query,
            "titles:archive",
            &object(vec![("id", Value::String(Titled::id(0)))]),
        ),
        hosted: false,
    }])?;
    let archived = answered(&driven, REFS)
        .and_then(|listed| listed.as_array().map(<[Value]>::to_vec))
        .unwrap_or_default()
        .iter()
        .map(|revision| {
            let text = |name: &str| match revision.get(name) {
                Some(Value::String(text)) => text.clone(),
                _ => String::new(),
            };
            (text("title"), text("code"))
        })
        .collect();
    Ok(Rejects {
        before,
        shown,
        archived,
    })
}

/// docs/spec/mutations/revisions.yaml, Archive
pub(super) fn rejects(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    for between in [
        Between::Nothing,
        Between::Reopened,
        Between::Later,
        Between::Rotated,
    ] {
        pass &= rejecting(pack, dir, n, between)?;
    }
    Ok(pass)
}

/// docs/spec/mutations/revisions.yaml, Archive, whatever stands between the push's answer and the
/// flip.
pub(super) fn rejecting(pack: &str, dir: &Path, n: u32, between: Between) -> Result<bool, String> {
    let (few, many) = (
        rejected(pack, &dir.join("rejected-n"), n, between)?,
        rejected(pack, &dir.join("rejected-10n"), 10 * n, between)?,
    );
    let (venue, reopen, after) = match between {
        Between::Reopened => (", the store reopened before the flip", "; reopened", "t0"),
        Between::Later => (", a later edit pending", "; a later edit pending", "t0f"),
        Between::Rotated => (
            ", a reclaim rotated its writer and the store reopened before the flip",
            "; rotated and reopened",
            "t0",
        ),
        Between::Nothing => ("", "", "t0"),
    };
    let flipped = |rejects: &Rejects| {
        rejects
            .archived
            .iter()
            .filter(|(title, code)| title == "t0e" && code == "EMBEDDED_REJECTED")
            .count() as u64
    };
    let listed = |rejects: &Rejects| {
        rejects
            .archived
            .iter()
            .map(|(title, code)| format!("{title} {code}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    println!(
        "stand {n} and {} rows: a held edit of row 0 a settle flipped after its push merged{venue} showed {} and {}, then {} and {}, kept as {} and {} rejected revisions ({}; {})",
        10 * n,
        few.before,
        many.before,
        few.shown,
        many.shown,
        few.archived.len(),
        many.archived.len(),
        listed(&few),
        listed(&many)
    );
    let lost = |rejects: &Rejects| {
        u64::from(
            !rejects
                .archived
                .iter()
                .any(|(title, code)| title == "t0e" && code == "EMBEDDED_REJECTED"),
        )
    };
    let mut pass = super::super::none(
        "Archive",
        &format!(
            "refused held writes no rejected revision keeps, a held record a settle flipped after its push merged{venue}"
        ),
        "writes",
        u64::from(n),
        lost(&few),
        lost(&many),
    );
    pass &= super::super::one(
        "Archive",
        &format!("rejected revisions the flipped held write keeps{reopen}"),
        "revisions",
        u64::from(n),
        flipped(&few),
        flipped(&many),
    );
    Ok(pass && few.shown == after && many.shown == after)
}

/// What a clear left of a held edit of row 0: its title before the clear, as the watch answered
/// it again after the clear, as a fresh watch of the cleared partition answers it, once the store
/// reopened, and whether the clear answered.
pub(super) struct Cleared {
    pub(in super::super) before: String,
    pub(in super::super) republished: String,
    /// What the open watch published after the clear, in order: `loading` or the row's title.
    pub(in super::super) trail: Vec<String>,
    pub(in super::super) watched: String,
    pub(in super::super) reopened: String,
    pub(in super::super) answered: bool,
}

/// docs/spec/sync/auth/partitions.yaml, Clear: a held edit of row 0 of `count` whose push the
/// deployment answered, its fold not landed, and then a clear. The partition's field copies go with
/// its rows, so the row shows the deployment's title as the cleared partition's pages answer it,
/// and again once the store reopened.
pub(super) fn cleared(pack: &str, dir: &Path, count: u32) -> Result<Cleared, String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Titled::new(count);
    deployment.flipping = true;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let window = object(vec![
        ("run", Value::String("r".to_owned())),
        ("lo", Value::Float64(0.0)),
        ("hi", Value::Float64(f64::from(count))),
    ]);
    let watched = |driven: &mut Driven| {
        driven.drive(vec![CoreInput::Watch {
            watch: WINDOW,
            provider: 0,
            request: request(CallKind::Query, "titles:window", &window),
            hosted: true,
        }])
    };
    watched(&mut driven)?;
    deployment.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "titles:edit",
        &object(vec![
            ("id", Value::String(Titled::id(0))),
            ("pos", Value::Float64(99.0)),
            ("remove", Value::Float64(0.0)),
            ("text", Value::String("e".to_owned())),
        ]),
    )?;
    deployment.answer(&mut driven)?;
    let first = |driven: &Driven| match answered(driven, WINDOW)
        .and_then(|rows| rows.as_array().and_then(|rows| rows.first().cloned()))
        .and_then(|row| row.get("title").cloned())
    {
        Some(Value::String(title)) => title,
        _ => "nothing".to_owned(),
    };
    let before = first(&driven);
    driven.published = Some(Vec::new());
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Reset { call }])?;
    let answered = matches!(driven.settled(call), Some(CoreAnswer::Done));
    deployment.answer(&mut driven)?;
    let republished = first(&driven);
    let trail = driven
        .published
        .iter()
        .flatten()
        .filter(|publication| publication.subscribers.contains(&WINDOW))
        .map(|publication| match &publication.answer {
            None => "loading".to_owned(),
            Some(CoreAnswer::Returned { value }) => Value::decode(value)
                .ok()
                .and_then(|rows| rows.as_array().and_then(|rows| rows.first().cloned()))
                .and_then(|row| row.get("title").cloned())
                .map_or_else(
                    || "no row".to_owned(),
                    |title| match title {
                        Value::String(title) => title,
                        _ => "untitled".to_owned(),
                    },
                ),
            Some(_) => "refused".to_owned(),
        })
        .collect();
    driven.drive(vec![CoreInput::Unwatch { watch: WINDOW }])?;
    watched(&mut driven)?;
    deployment.answer(&mut driven)?;
    let rewatched = first(&driven);
    let step = driven.step;
    driven
        .core
        .close(super::super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    drop(driven);
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(&db, true, 8, step + 2)?;
    started(&mut driven, &root, true)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    watched(&mut driven)?;
    deployment.answer(&mut driven)?;
    Ok(Cleared {
        before,
        republished,
        trail,
        watched: rewatched,
        reopened: first(&driven),
        answered,
    })
}

/// docs/spec/sync/auth/partitions.yaml, Clear
pub(super) fn clears(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (few, many) = (
        cleared(pack, &dir.join("cleared-n"), n)?,
        cleared(pack, &dir.join("cleared-10n"), 10 * n)?,
    );
    println!(
        "stand {n} and {} rows: a held edit of row 0 whose push merged showed {} and {}, then after a clear (answered {} and {}) {} and {} (the open watch published [{}] and [{}]), watched again {} and {}, then reopened {} and {}",
        10 * n,
        few.before,
        many.before,
        few.answered,
        many.answered,
        few.republished,
        many.republished,
        few.trail.join(", "),
        many.trail.join(", "),
        few.watched,
        many.watched,
        few.reopened,
        many.reopened
    );
    let shown = |cleared: &Cleared| {
        u64::from(cleared.republished != "t0")
            + u64::from(cleared.watched != "t0")
            + u64::from(cleared.reopened != "t0")
    };
    let pass = super::super::none(
        "Clear",
        "views not showing the partition a clear emptied, its open watch, watched again and after a reopen",
        "views",
        u64::from(n),
        shown(&few),
        shown(&many),
    );
    Ok(pass && few.answered && many.answered)
}
