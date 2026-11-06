//! `stand <pack> [dir]`: `watch:shown` paged online, then offline after inserts between each
//! page's stand and its sealed cursor, against a deployment whose pages spend their read on
//! filtered rows (docs/spec/sync/pages.yaml, Stand; docs/spec/queries/pagination.yaml, Short,
//! Reloaded): no row listed twice, missed or out of order, and no early `done`.

use std::path::Path;
use std::process::ExitCode;

use binding::{CallKind, CoreAnswer, CoreEffect, CoreInput};
use value::{Object, Value};

use super::device::{request, Driven};

const RUN: &str = "stand";
const PAGE: u32 = 4;
const READ: u32 = 5;
const HIDDEN: &str = "hidden";

fn object(fields: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (name, value) in fields {
        object.insert(name, value);
    }
    Value::Object(object)
}

/// Whether the deployment's row `at` is filtered out: the first page's read and three of every
/// seven rows after it.
const fn hidden(at: u32) -> bool {
    at < READ || at % 7 >= 4
}

struct Deployment {
    count: u32,
    socket: u32,
    version: u64,
    served: super::driver::Served,
    behind: u32,
    unstood: u32,
}

struct Ended {
    read: Vec<u32>,
    returned: Vec<u32>,
    cursor: u32,
    done: bool,
}

impl Deployment {
    fn id(at: u32) -> String {
        super::store::convex_id(usize::try_from(at).unwrap_or(usize::MAX))
    }

    fn unsealed(token: &str) -> Option<u32> {
        token.strip_prefix('s')?.parse().ok()
    }

    fn ended(&self, open: &serde_json::Value) -> Ended {
        let options = &open["args"]["paginationOpts"];
        let start = options["cursor"]
            .as_str()
            .and_then(Self::unsealed)
            .map_or(0, |at| at + 1);
        let pinned = open["end"]["cursor"]
            .as_str()
            .and_then(Self::unsealed)
            .or_else(|| {
                let row = open["end"]["rowId"].as_str()?;
                (0..self.count).find(|at| Self::id(*at) == row)
            });
        let open = open.get("end").is_none();
        let (mut read, mut returned) = (Vec::new(), Vec::new());
        for at in start..self.count {
            if pinned.is_some_and(|end| at > end) {
                break;
            }
            read.push(at);
            if !hidden(at) {
                returned.push(at);
            }
            let counted =
                |rows: &[u32], most: u32| u32::try_from(rows.len()).is_ok_and(|rows| rows >= most);
            if open && (counted(&returned, PAGE) || counted(&read, READ)) {
                return Ended {
                    read,
                    returned,
                    cursor: at,
                    done: false,
                };
            }
        }
        let cursor = pinned.or_else(|| returned.last().copied()).unwrap_or(start);
        Ended {
            read,
            returned,
            cursor,
            done: pinned.is_none(),
        }
    }

    fn pages(&self) -> u32 {
        let (mut pages, mut cursor) = (1, serde_json::Value::Null);
        loop {
            let ended = self
                .ended(&serde_json::json!({ "args": { "paginationOpts": { "cursor": cursor } } }));
            if ended.done {
                return pages;
            }
            pages += 1;
            cursor = serde_json::Value::String(format!("s{}", ended.cursor));
        }
    }

    fn cursor(cursor: u32, stand: Option<u32>) -> String {
        stand.map_or_else(
            || format!(r#"{{\"e\":\"s{cursor}\"}}"#),
            |stand| {
                format!(
                    r#"{{\"k\":[[{stand}],[{stand}],[\"{}\"]],\"e\":\"s{cursor}\"}}"#,
                    Self::id(stand)
                )
            },
        )
    }

    fn page(&mut self, open: &serde_json::Value) -> String {
        let ended = self.ended(open);
        let stand = ended.returned.last().copied();
        if !ended.done {
            match stand {
                None => self.unstood += 1,
                Some(stand) if stand < ended.cursor => self.behind += 1,
                Some(_) => {}
            }
        }
        let (mut members, mut changes, mut skeleton, mut spliced) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for at in &ended.read {
            let id = Self::id(*at);
            let body = if hidden(*at) {
                HIDDEN.to_owned()
            } else {
                format!("{at}:")
            };
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{at},"run":"{RUN}","n":{at},"body":"{body}"}}}}"#
            ));
        }
        for (index, at) in ended.returned.iter().enumerate() {
            skeleton.push("null");
            spliced.push(format!(
                r#"{{"path":"/page/{index}","table":"watch","rowId":"{}"}}"#,
                Self::id(*at)
            ));
        }
        format!(
            r#"{{"members":[{}],"changes":[{}],"files":[],"result":{{"page":[{}],"isDone":{},"continueCursor":"{}","pageStatus":null,"splitCursor":null}},"resultRows":[{}],"resultFields":[],"resultHash":"{}:{}"}}"#,
            members.join(","),
            changes.join(","),
            skeleton.join(","),
            ended.done,
            Self::cursor(ended.cursor, stand),
            spliced.join(","),
            ended.read.first().copied().unwrap_or(self.count),
            ended.cursor,
        )
    }

    fn reply(&mut self, message: &str) -> Result<Option<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    if add["type"] != "Add" {
                        continue;
                    }
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    let request = &add["args"][0]["request"];
                    let value = match request["kind"].as_str() {
                        Some("open") => {
                            let value = format!(
                                r#"{{"pages":[{}],"spans":[{{"at":0,"cursor":{}}}]}}"#,
                                self.page(request),
                                request["args"]["paginationOpts"]["cursor"]
                            );
                            self.served.keep(&value);
                            value
                        }
                        _ => match self.served.answer(query, request) {
                            Some(answer) => answer?,
                            None => continue,
                        },
                    };
                    updates.push(format!(
                        r#"{{"type":"QueryUpdated","queryId":{query},"value":{value},"logLines":[]}}"#
                    ));
                }
                let text = format!(
                    r#"{{"type":"Transition","startVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{new},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
                    frame["baseVersion"].as_u64().unwrap_or(0),
                    super::driver::timestamp(self.version),
                    super::driver::timestamp(self.version + 1),
                    updates.join(",")
                );
                self.version += 1;
                Ok(Some(text))
            }
            _ => Ok(None),
        }
    }

    fn answer(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.socket = socket;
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
}

fn answered(driven: &Driven, watch: u32) -> Option<Value> {
    driven
        .published
        .iter()
        .flatten()
        .rev()
        .find(|publication| publication.subscribers.contains(&watch))
        .and_then(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => Value::decode(value).ok(),
            _ => None,
        })
}

fn listed(driven: &Driven, pages: u32) -> Result<Vec<f64>, String> {
    let mut listed = Vec::new();
    for page in 1..=pages {
        let answer =
            answered(driven, page).ok_or_else(|| format!("page {page} answers nothing"))?;
        for row in answer
            .get("page")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("page {page} answers no page"))?
        {
            match row.get("n") {
                Some(Value::Float64(n)) => listed.push(*n),
                _ => return Err(format!("page {page} lists a row with no `n`")),
            }
        }
    }
    Ok(listed)
}

fn checked(listed: &[f64], shown: &[f64]) -> (u64, u64, u64) {
    let twice = listed
        .iter()
        .enumerate()
        .filter(|(at, n)| listed[..*at].contains(n))
        .count();
    let missed = shown.iter().filter(|n| !listed.contains(n)).count();
    let back = listed.windows(2).filter(|pair| pair[1] < pair[0]).count();
    let count = |value: usize| u64::try_from(value).unwrap_or(u64::MAX);
    (count(twice), count(missed), count(back))
}

struct Paged {
    early: u64,
    venues: [(u64, u64, u64); 3],
    behind: u32,
    unstood: u32,
}

fn paged(pack: &str, dir: &Path, count: u32) -> Result<Paged, String> {
    let mut driven = Driven::opened(pack, dir, true, &|_| Ok(()))?;
    let mut deployment = Deployment {
        count,
        socket: 0,
        version: 0,
        served: super::driver::Served::default(),
        behind: 0,
        unstood: 0,
    };
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let mut cursor = Value::Null;
    let mut pages = 0;
    loop {
        pages += 1;
        let args = object(vec![
            ("run", Value::String(RUN.to_owned())),
            (
                "paginationOpts",
                object(vec![
                    ("numItems", Value::Float64(f64::from(PAGE))),
                    ("cursor", cursor),
                    ("maximumRowsRead", Value::Float64(f64::from(READ))),
                ]),
            ),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch: pages,
            provider: 0,
            request: request(CallKind::Query, "watch:shown", &args),
            hosted: true,
        }])?;
        deployment.answer(&mut driven)?;
        let answer =
            answered(&driven, pages).ok_or_else(|| format!("page {pages} answered nothing"))?;
        if answer.get("isDone") == Some(&Value::Boolean(true)) {
            break;
        }
        cursor = answer
            .get("continueCursor")
            .cloned()
            .ok_or("a page has no continueCursor")?;
        if pages > count {
            return Err("the list never ended".to_owned());
        }
    }
    let shown: Vec<f64> = (0..count)
        .filter(|at| !hidden(*at))
        .map(f64::from)
        .collect();
    let online = checked(&listed(&driven, pages)?, &shown);
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let offline = checked(&listed(&driven, pages)?, &shown);
    let mut inserted = shown;
    let gaps = std::iter::once(-1.0).chain(
        (READ..count)
            .filter(|at| hidden(*at) && !hidden(at - 1))
            .map(|at| f64::from(at) + 0.5),
    );
    for at in gaps {
        driven.call(
            CallKind::Mutation,
            "watch:seed",
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("count", Value::Float64(1.0)),
                ("bytes", Value::Float64(8.0)),
                ("from", Value::Float64(at)),
            ]),
        )?;
        inserted.push(at);
    }
    let written = checked(&listed(&driven, pages)?, &inserted);
    Ok(Paged {
        early: u64::from(deployment.pages().saturating_sub(pages)),
        venues: [online, offline, written],
        behind: deployment.behind,
        unstood: deployment.unstood,
    })
}

fn gates(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 40;
    let small = paged(pack, &dir.join("n"), n)?;
    let large = paged(pack, &dir.join("10n"), 10 * n)?;
    println!(
        "stand {n} and {} rows: {} and {} pages ended past their stand, {} and {} with none",
        10 * n,
        small.behind,
        large.behind,
        small.unstood,
        large.unstood
    );
    let mut pass = small.behind > 0 && small.unstood > 0;
    pass &= super::none(
        "Stand",
        "pages the list ended before, online",
        "pages",
        u64::from(n),
        small.early,
        large.early,
    );
    for (at, venue) in ["online", "offline", "offline after inserts"]
        .iter()
        .enumerate()
    {
        let (few, many) = (small.venues[at], large.venues[at]);
        for (name, unit, few, many) in [
            ("rows listed twice", "rows", few.0, many.0),
            ("rows missed", "rows", few.1, many.1),
            ("rows out of order", "steps back", few.2, many.2),
        ] {
            pass &= super::none(
                "Stand",
                &format!("{name}, {venue}"),
                unit,
                u64::from(n),
                few,
                many,
            );
        }
    }
    Ok(pass)
}

pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench scale stand <pack> [dir]");
        return ExitCode::FAILURE;
    };
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("stand-harness"),
        std::path::PathBuf::from,
    );
    let gated = gates(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match gated {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
