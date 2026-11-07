//! `stand <pack> [dir]`: `watch:shown` paged online, then offline after inserts between each
//! page's stand and its sealed cursor, against a deployment whose pages spend their read on
//! filtered rows (docs/spec/sync/pages.yaml, Stand; docs/spec/queries/pagination.yaml, Short,
//! Reloaded, Complete, Taken, Refused): no row listed twice, missed or out of order, and no early
//! `done`.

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
    seen: u64,
    served: super::driver::Served,
    behind: u32,
    unstood: u32,
    unstood_ends: bool,
    withheld_ends: bool,
    withheld: Vec<u32>,
    identified: bool,
    items: Items,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Items {
    Plain,
    Reversed,
    Boxed,
}

impl Items {
    const fn query(self) -> &'static str {
        match self {
            Self::Plain => "watch:shown",
            Self::Reversed => "watch:reversed",
            Self::Boxed => "watch:boxed",
        }
    }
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

    /// The row `boundary` names, else, for a row this deployment never held, the first at or
    /// past the values it names, as a deleted row's boundary stands before every row holding them.
    fn bound(&self, boundary: &serde_json::Value) -> Option<(u32, bool)> {
        let row = boundary["rowId"].as_str()?;
        if let Some(at) = (0..self.count).find(|at| Self::id(*at) == row) {
            return Some((at, true));
        }
        let n = boundary["values"]
            .as_array()?
            .iter()
            .find(|value| value["field"] == "n")?["value"]
            .as_f64()?;
        Some((
            (0..self.count)
                .find(|at| f64::from(*at) >= n)
                .unwrap_or(self.count),
            false,
        ))
    }

    fn ended(&self, open: &serde_json::Value) -> Ended {
        let options = &open["args"]["paginationOpts"];
        let start = options["cursor"]
            .as_str()
            .and_then(Self::unsealed)
            .map(|at| at + 1)
            .or_else(|| {
                let (at, exact) = self.bound(&open["boundary"])?;
                Some(if exact { at + 1 } else { at })
            })
            .unwrap_or(0);
        let pinned = open["end"]["cursor"]
            .as_str()
            .and_then(Self::unsealed)
            .or_else(|| match self.bound(&open["end"])? {
                (at, true) => Some(at),
                (at, false) => at.checked_sub(1),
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
        let withheld = if self.items == Items::Reversed {
            ended.returned.first()
        } else {
            ended.returned.last()
        }
        .copied()
        .filter(|_| self.withheld_ends && !ended.done);
        let stand = ended
            .returned
            .iter()
            .rev()
            .copied()
            .find(|at| Some(*at) != withheld);
        let named = stand.filter(|_| !(self.unstood_ends && open.get("end").is_some()));
        if let Some(at) = withheld.filter(|at| !self.withheld.contains(at)) {
            self.withheld.push(at);
        }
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
            if Some(*at) == withheld {
                changes.push(format!(
                    r#"{{"table":"watch","rowId":"{id}","withheld":true}}"#
                ));
                continue;
            }
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{at},"run":"{RUN}","n":{at},"body":"{body}"}}}}"#
            ));
        }
        let order: Vec<u32> = if self.items == Items::Reversed {
            ended.returned.iter().rev().copied().collect()
        } else {
            ended.returned.clone()
        };
        for (index, at) in order.iter().enumerate() {
            let boxed = self.items == Items::Boxed;
            if Some(*at) == withheld {
                let item = format!(r#"{{"_id":"{}","n":{at}}}"#, Self::id(*at));
                skeleton.push(if boxed {
                    format!(r#"{{"row":{item},"n":{at}}}"#)
                } else {
                    item
                });
                continue;
            }
            let (item, path) = if boxed {
                (format!(r#"{{"row":null,"n":{at}}}"#), "/row")
            } else {
                ("null".to_owned(), "")
            };
            skeleton.push(item);
            spliced.push(format!(
                r#"{{"path":"/page/{index}{path}","table":"watch","rowId":"{}"}}"#,
                Self::id(*at)
            ));
        }
        format!(
            r#"{{"members":[{}],"changes":[{}],"files":[],"result":{{"page":[{}],"isDone":{},"continueCursor":"{}","pageStatus":null,"splitCursor":null}},"resultRows":[{}],{}"resultHash":"{}:{}"}}"#,
            members.join(","),
            changes.join(","),
            skeleton.join(","),
            ended.done,
            Self::cursor(ended.cursor, named),
            spliced.join(","),
            if withheld.is_some() {
                r#""withheld":true,"#
            } else {
                ""
            },
            ended.read.first().copied().unwrap_or(self.count),
            ended.cursor,
        )
    }

    fn window(&self, request: &serde_json::Value) -> String {
        let args = &request["args"];
        let (lo, hi) = (
            args["lo"].as_f64().unwrap_or(0.0),
            args["hi"].as_f64().unwrap_or(0.0),
        );
        let (mut members, mut changes, mut spliced) = (Vec::new(), Vec::new(), Vec::new());
        let rows = (0..self.count).filter(|at| (lo..hi).contains(&f64::from(*at)));
        for (index, at) in rows.enumerate() {
            let id = Self::id(at);
            let body = if hidden(at) {
                HIDDEN.to_owned()
            } else {
                format!("{at}:")
            };
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{at},"run":"{RUN}","n":{at},"body":"{body}"}}}}"#
            ));
            spliced.push(format!(
                r#"{{"path":"/{index}","table":"watch","rowId":"{id}"}}"#
            ));
        }
        format!(
            r#"{{"pages":[{{"members":[{}],"changes":[{}],"files":[],"result":[{}],"resultRows":[{}],"resultHash":"w{}"}}],"spans":[{{"at":0}}]}}"#,
            members.join(","),
            changes.join(","),
            vec!["null"; spliced.len()].join(","),
            spliced.join(","),
            args["lo"]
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
                        Some("open") if request["functionName"] == "watch:window" => {
                            self.window(request)
                        }
                        Some("identity") if self.identified => format!(
                            r#"{{"contractId":"{}","identityKey":"","identity":null,"epoch":null,"deployment":{{"name":"d","region":null,"class":"s"}}}}"#,
                            storage::CURRENT_WIRE_CONTRACT_ID
                        ),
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
                    super::driver::timestamp(self.seen),
                    super::driver::timestamp(self.version + 1),
                    updates.join(",")
                );
                self.version += 1;
                self.seen = self.version;
                Ok(Some(text))
            }
            Some("Mutation") => {
                let request = &frame["args"][0]["request"];
                let answers: Vec<String> = request["records"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|record| {
                        format!(
                            r#"{{"outcome":"rejected","readyThrough":{},"rows":[],"error":{{"code":"EMBEDDED_REJECTED","reason":"refused"}}}}"#,
                            record["counter"].as_i64().unwrap_or(-1)
                        )
                    })
                    .collect();
                Ok(Some(format!(
                    r#"{{"type":"MutationResponse","requestId":{},"success":true,"result":{{"answers":[{}],"room":8192}}}}"#,
                    frame["requestId"].as_u64().unwrap_or(0),
                    answers.join(",")
                )))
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
                        self.seen = 0;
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
        listed.extend(rows(&answer).map_err(|error| format!("page {page}: {error}"))?);
    }
    Ok(listed)
}

fn repaged(
    driven: &mut Driven,
    deployment: &mut Deployment,
    pages: u32,
) -> Result<(Vec<f64>, u64), String> {
    let mut cursor = Value::Null;
    for page in 1..=pages {
        let held = answered(driven, page);
        driven.drive(vec![CoreInput::Watch {
            watch: page,
            provider: 0,
            request: request(
                CallKind::Query,
                deployment.items.query(),
                &shown_args(cursor),
            ),
            hosted: true,
        }])?;
        deployment.answer(driven)?;
        let next = answered(driven, page).or(held);
        cursor = match next.as_ref().map(continued).transpose()?.flatten() {
            Some(next) => next,
            None => break,
        };
    }
    answering(driven, pages)
}

fn answering(driven: &Driven, pages: u32) -> Result<(Vec<f64>, u64), String> {
    ordered(driven, pages, false)
}

fn ordered(driven: &Driven, pages: u32, reversed: bool) -> Result<(Vec<f64>, u64), String> {
    let (mut listed, mut refused) = (Vec::new(), 0);
    for page in 1..=pages {
        match answered(driven, page) {
            Some(answer) => {
                let mut rows = rows(&answer).map_err(|error| format!("page {page}: {error}"))?;
                if reversed {
                    rows.reverse();
                }
                listed.extend(rows);
            }
            None => refused += 1,
        }
    }
    Ok((listed, refused))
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

fn watched(
    driven: &mut Driven,
    deployment: &mut Deployment,
    page: u32,
    cursor: Value,
) -> Result<Value, String> {
    asked(driven, deployment, page, vec![("cursor", cursor)])
}

fn paginated(options: Vec<(&str, Value)>) -> Value {
    let mut paged = vec![
        ("numItems", Value::Float64(f64::from(PAGE))),
        ("maximumRowsRead", Value::Float64(f64::from(READ))),
    ];
    paged.extend(options);
    object(vec![
        ("run", Value::String(RUN.to_owned())),
        ("paginationOpts", object(paged)),
    ])
}

fn shown_args(cursor: Value) -> Value {
    paginated(vec![("cursor", cursor)])
}

fn asked(
    driven: &mut Driven,
    deployment: &mut Deployment,
    page: u32,
    options: Vec<(&str, Value)>,
) -> Result<Value, String> {
    driven.drive(vec![CoreInput::Watch {
        watch: page,
        provider: 0,
        request: request(
            CallKind::Query,
            deployment.items.query(),
            &paginated(options),
        ),
        hosted: true,
    }])?;
    deployment.answer(driven)?;
    answered(driven, page).ok_or_else(|| format!("page {page} answered nothing"))
}

fn continued(answer: &Value) -> Result<Option<Value>, String> {
    if answer.get("isDone") == Some(&Value::Boolean(true)) {
        return Ok(None);
    }
    answer
        .get("continueCursor")
        .cloned()
        .map(Some)
        .ok_or_else(|| "a page has no continueCursor".to_owned())
}

fn started(driven: &mut Driven, root: &str, online: bool) -> Result<(), String> {
    if let Some(failure) = driven.install(root.to_owned(), None, Vec::new())? {
        return Err(format!("install: {}", failure.message));
    }
    let call = driven.next_call();
    let start = CoreInput::Start {
        call,
        options: super::device::remote_options(root)?,
    };
    let jobs = CoreInput::Jobs { local: true };
    driven.drive(if online {
        vec![jobs, start]
    } else {
        vec![CoreInput::Network { online: false }, jobs, start]
    })
}

fn opened(pack: &str, dir: &Path, count: u32) -> Result<(Driven, Deployment, String), String> {
    identified(pack, dir, count, false)
}

/// [`opened`], its deployment answering the device's identity read when `identified`, which
/// a push waits for.
fn identified(
    pack: &str,
    dir: &Path,
    count: u32,
    identified: bool,
) -> Result<(Driven, Deployment, String), String> {
    let (mut driven, root) = Driven::prepared(pack, None, dir, true, &|_| Ok(()))?;
    started(&mut driven, &root, true)?;
    let mut deployment = Deployment {
        count,
        socket: 0,
        version: 0,
        seen: 0,
        served: super::driver::Served::default(),
        behind: 0,
        unstood: 0,
        unstood_ends: false,
        withheld_ends: false,
        withheld: Vec::new(),
        identified,
        items: Items::Plain,
    };
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    Ok((driven, deployment, root))
}

/// docs/spec/queries/pagination.yaml, Complete: pages opened offline past the ones held online.
fn unheld(pack: &str, dir: &Path, count: u32, held: u32) -> Result<((u64, u64, u64), u64), String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    let mut cursor = Value::Null;
    for page in 1..=held {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before going offline")?;
    }
    let stored = listed(&driven, held)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let mut pages = held;
    while pages <= held + count {
        pages += 1;
        let answer = watched(&mut driven, &mut deployment, pages, cursor)?;
        let Some(next) = continued(&answer)? else {
            break;
        };
        cursor = next;
    }
    Ok((
        checked(&listed(&driven, pages)?, &stored),
        u64::from(pages - held - 1),
    ))
}

/// docs/spec/queries/pagination.yaml, Complete: pages reopened offline, then a row deleted; and
/// the pages among them that answered done offline, none of whose copies is done (Short).
fn reloaded(pack: &str, dir: &Path, count: u32) -> Result<((u64, u64, u64), u64), String> {
    const HELD: u32 = 3;
    let (mut driven, mut deployment, root) = opened(pack, dir, count)?;
    let mut cursor = Value::Null;
    for page in 1..=HELD {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before the reload")?;
    }
    let mut held = listed(&driven, HELD)?;
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    drop(driven);
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(&db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let mut cursor = Value::Null;
    let mut second = None;
    let mut done = 0;
    for page in 1..=HELD {
        let answer = watched(&mut driven, &mut deployment, page, cursor.clone())?;
        if page == 2 {
            second = answer
                .get("page")
                .and_then(Value::as_array)
                .and_then(|rows| rows.first())
                .and_then(|row| row.get("n"))
                .and_then(|n| match n {
                    Value::Float64(n) => Some(*n),
                    _ => None,
                });
        }
        match continued(&answer)? {
            Some(next) => cursor = next,
            None => done += 1,
        }
    }
    let dropped = second.ok_or("the reloaded second page lists no row")?;
    driven.call(
        CallKind::Mutation,
        "watch:drop",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("n", Value::Float64(dropped)),
        ]),
    )?;
    held.retain(|n| n.to_bits() != dropped.to_bits());
    Ok((checked(&listed(&driven, HELD)?, &held), done))
}

/// docs/spec/queries/pagination.yaml, Refused: pages opened offline past the ones held online, the
/// first ending on a row this device inserted, then online, where the deployment refuses it.
fn refused(
    pack: &str,
    dir: &Path,
    count: u32,
    held: u32,
    withheld: bool,
) -> Result<Refused, String> {
    let (mut driven, mut deployment, _) = identified(pack, dir, count, true)?;
    deployment.withheld_ends = withheld;
    let mut cursor = Value::Null;
    for page in 1..=held {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before going offline")?;
    }
    let from = listed(&driven, held)?.last().copied().unwrap_or_default();
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(f64::from(PAGE + 1))),
            ("bytes", Value::Float64(8.0)),
            ("from", Value::Float64(from + 0.5)),
        ]),
    )?;
    let mut pages = held;
    loop {
        pages += 1;
        let answer = watched(&mut driven, &mut deployment, pages, cursor)?;
        let Some(next) = continued(&answer)? else {
            break;
        };
        cursor = next;
        if pages > count {
            return Err("the offline list never ended".to_owned());
        }
    }
    driven.drive(vec![CoreInput::Network { online: true }])?;
    deployment.answer(&mut driven)?;
    while let Some(next) = answered(&driven, pages)
        .as_ref()
        .map(continued)
        .transpose()?
        .flatten()
    {
        pages += 1;
        driven.drive(vec![CoreInput::Watch {
            watch: pages,
            provider: 0,
            request: request(CallKind::Query, deployment.items.query(), &shown_args(next)),
            hosted: true,
        }])?;
        deployment.answer(&mut driven)?;
        if pages > 2 * count {
            return Err("the online list never ended".to_owned());
        }
    }
    let (listed, loading) = answering(&driven, pages)?;
    let shown = shown(count);
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, &shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

struct Refused {
    listed: Listed,
    loading: u64,
    foreign: u64,
}

fn rows(answer: &Value) -> Result<Vec<f64>, String> {
    answer
        .get("page")
        .and_then(Value::as_array)
        .ok_or("a page answers no page")?
        .iter()
        .map(|row| match row.get("n") {
            Some(Value::Float64(n)) => Ok(*n),
            _ => Err("a page lists a row with no `n`".to_owned()),
        })
        .collect()
}

/// docs/spec/queries/pagination.yaml, Taken: a page reloaded offline with no copy of its own
/// answers the longer copy a split's first half left from its start.
fn taken(pack: &str, dir: &Path, count: u32) -> Result<(u64, u64, u64), String> {
    const SPANNED: u32 = 3;
    let (mut driven, mut deployment, root) = opened(pack, dir, count)?;
    deployment.unstood_ends = true;
    let mut cursor = Value::Null;
    for page in 1..=SPANNED {
        let answer = watched(&mut driven, &mut deployment, page, cursor)?;
        cursor = continued(&answer)?.ok_or("the list ended before the split")?;
    }
    let half = asked(
        &mut driven,
        &mut deployment,
        SPANNED + 1,
        vec![("cursor", Value::Null), ("endCursor", cursor)],
    )?;
    let held = rows(&half)?;
    driven.drive(
        (1..=SPANNED)
            .map(|watch| CoreInput::Unwatch { watch })
            .collect(),
    )?;
    deployment.answer(&mut driven)?;
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    drop(driven);
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(&db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    let mut cursor = Value::Null;
    let mut pages = 0;
    loop {
        pages += 1;
        let options = vec![("cursor", cursor), ("id", Value::Float64(2.0))];
        let answer = asked(&mut driven, &mut deployment, pages, options)?;
        let Some(next) = continued(&answer)? else {
            break;
        };
        cursor = next;
        if pages > count {
            return Err("the reloaded list never ended".to_owned());
        }
    }
    Ok(checked(&listed(&driven, pages)?, &held))
}

fn through(driven: &mut Driven, deployment: &mut Deployment, count: u32) -> Result<u32, String> {
    let mut cursor = Value::Null;
    let mut pages = 0;
    loop {
        pages += 1;
        let answer = watched(driven, deployment, pages, cursor)?;
        let Some(next) = continued(&answer)? else {
            return Ok(pages);
        };
        cursor = next;
        if pages > count {
            return Err("the list never ended".to_owned());
        }
    }
}

fn shown(count: u32) -> Vec<f64> {
    (0..count)
        .filter(|at| !hidden(*at))
        .map(f64::from)
        .collect()
}

/// docs/spec/queries/watches.yaml, Unreturned
fn withheld(pack: &str, dir: &Path, count: u32) -> Result<Withheld, String> {
    let (mut driven, mut deployment, root) = opened(pack, dir, count)?;
    deployment.withheld_ends = true;
    let pages = through(&mut driven, &mut deployment, count)?;
    let shown = shown(count);
    let online = checked(&listed(&driven, pages)?, &shown);
    let mut cursors = vec![Value::Null];
    for page in 1..pages {
        let answer = answered(&driven, page).ok_or("a page answered nothing online")?;
        cursors.push(continued(&answer)?.ok_or("a page before the last is done")?);
    }
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let (again_paged, mut refused) = repaged(&mut driven, &mut deployment, pages)?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(format!("{RUN}-elsewhere"))),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(8.0)),
        ]),
    )?;
    let (written, again) = answering(&driven, pages)?;
    refused += again;
    let step = driven.step;
    driven
        .core
        .close(super::device::now(step + 1))
        .map_err(|error| error.to_string())?;
    drop(driven);
    let db = dir.join("device.db").to_string_lossy().into_owned();
    let mut driven = Driven::after(&db, true, 8, step + 2)?;
    started(&mut driven, &root, false)?;
    deployment.answer(&mut driven)?;
    driven.published = Some(Vec::new());
    for (page, cursor) in (1..).zip(cursors) {
        driven.drive(vec![CoreInput::Watch {
            watch: page,
            provider: 0,
            request: request(
                CallKind::Query,
                deployment.items.query(),
                &shown_args(cursor),
            ),
            hosted: true,
        }])?;
    }
    let (reloaded, again) = answering(&driven, pages)?;
    refused += again;
    let offline = [again_paged, written, reloaded]
        .iter()
        .map(|listed| checked(listed, &shown))
        .fold((0, 0, 0), |sum, venue| {
            (sum.0 + venue.0, sum.1 + venue.1, sum.2 + venue.2)
        });
    Ok(Withheld {
        online,
        offline,
        refused,
    })
}

/// docs/spec/queries/watches.yaml, Upgraded
fn held(
    pack: &str,
    dir: &Path,
    count: u32,
    items: Items,
) -> Result<(Driven, Deployment, u32, Vec<u32>), String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    deployment.withheld_ends = true;
    deployment.items = items;
    let pages = through(&mut driven, &mut deployment, count)?;
    let held = deployment.withheld.clone();
    for (watch, at) in (pages + 1..).zip(&held) {
        let args = object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("lo", Value::Float64(f64::from(*at))),
            ("hi", Value::Float64(f64::from(*at + 1))),
        ]);
        driven.drive(vec![CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, "watch:window", &args),
            hosted: true,
        }])?;
        deployment.answer(&mut driven)?;
    }
    Ok((driven, deployment, pages, held))
}

/// docs/spec/queries/watches.yaml, Upgraded
fn upgraded(pack: &str, dir: &Path, count: u32, items: Items) -> Result<Withheld, String> {
    let reversed = items == Items::Reversed;
    let (mut driven, mut deployment, pages, held) = held(pack, dir, count, items)?;
    let first = held
        .first()
        .copied()
        .ok_or("no page ended on a withheld row")?;
    let mut shown = shown(count);
    let online = checked(&ordered(&driven, pages, reversed)?.0, &shown);
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let inserted = f64::from(first) + 0.5;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &object(vec![
            ("run", Value::String(RUN.to_owned())),
            ("count", Value::Float64(1.0)),
            ("bytes", Value::Float64(8.0)),
            ("from", Value::Float64(inserted)),
        ]),
    )?;
    shown.push(inserted);
    shown.sort_by(f64::total_cmp);
    let (offline, refused) = ordered(&driven, pages, reversed)?;
    Ok(Withheld {
        online,
        offline: checked(&offline, &shown),
        refused,
    })
}

/// docs/spec/sync/pages.yaml, Stand
fn moved(pack: &str, dir: &Path, count: u32) -> Result<Refused, String> {
    let (mut driven, mut deployment, pages, held) = held(pack, dir, count, Items::Plain)?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    deployment.answer(&mut driven)?;
    let mut shown = shown(count);
    let moves = [
        (RUN, f64::from(count) + 0.25),
        ("elsewhere", 0.0),
        (RUN, -0.5),
    ];
    for (at, (into, to)) in held.iter().zip(moves) {
        driven.call(
            CallKind::Mutation,
            "watch:move",
            &object(vec![
                ("run", Value::String(RUN.to_owned())),
                ("n", Value::Float64(f64::from(*at))),
                ("into", Value::String(into.to_owned())),
                ("to", Value::Float64(to)),
            ]),
        )?;
        shown.retain(|n| n.to_bits() != f64::from(*at).to_bits());
        if into == RUN {
            shown.push(to);
        }
    }
    shown.sort_by(f64::total_cmp);
    let (listed, loading) = answering(&driven, pages)?;
    let foreign = listed.iter().filter(|n| !shown.contains(n)).count();
    Ok(Refused {
        listed: checked(&listed, &shown),
        loading,
        foreign: u64::try_from(foreign).unwrap_or(u64::MAX),
    })
}

fn paged(pack: &str, dir: &Path, count: u32) -> Result<Paged, String> {
    let (mut driven, mut deployment, _) = opened(pack, dir, count)?;
    let pages = through(&mut driven, &mut deployment, count)?;
    let shown = shown(count);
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

type Listed = (u64, u64, u64);

struct Withheld {
    online: Listed,
    offline: Listed,
    refused: u64,
}

fn venue(item: &str, venue: &str, n: u32, few: &Withheld, many: &Withheld) -> bool {
    let mut pass = listing(
        item,
        &format!("online, {venue}"),
        n,
        few.online,
        many.online,
    );
    let offline = format!("offline, {venue}");
    pass &= listing(item, &offline, n, few.offline, many.offline);
    pass &= super::none(
        item,
        &format!("pages refused, {offline}"),
        "pages",
        u64::from(n),
        few.refused,
        many.refused,
    );
    pass
}

fn listing(item: &str, venue: &str, n: u32, few: Listed, many: Listed) -> bool {
    let mut pass = true;
    for (name, unit, few, many) in [
        ("rows listed twice", "rows", few.0, many.0),
        ("rows missed", "rows", few.1, many.1),
        ("rows out of order", "steps back", few.2, many.2),
    ] {
        pass &= super::none(
            item,
            &format!("{name}, {venue}"),
            unit,
            u64::from(n),
            few,
            many,
        );
    }
    pass
}

fn refusal(
    (item, foreign): (&str, &str),
    venue: &str,
    n: u32,
    few: &Refused,
    many: &Refused,
) -> bool {
    let mut pass = listing(item, venue, n, few.listed, many.listed);
    pass &= super::none(
        item,
        &format!("pages answering nothing, {venue}"),
        "pages",
        u64::from(n),
        few.loading,
        many.loading,
    );
    pass &= super::none(
        item,
        &format!("{foreign}, {venue}"),
        "rows",
        u64::from(n),
        few.foreign,
        many.foreign,
    );
    pass
}

fn upgrades(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    pass &= venue(
        "Upgraded",
        "each withheld row held whole, a row inserted after the first",
        n,
        &upgraded(pack, &dir.join("upgraded-n"), n, Items::Plain)?,
        &upgraded(pack, &dir.join("upgraded-10n"), 10 * n, Items::Plain)?,
    );
    pass &= venue(
        "Stand",
        "each page's rows reversed, its first withheld and held whole, a row inserted after it",
        n,
        &upgraded(pack, &dir.join("reversed-n"), n, Items::Reversed)?,
        &upgraded(pack, &dir.join("reversed-10n"), 10 * n, Items::Reversed)?,
    );
    pass &= venue(
        "Stand",
        "each row wrapped, the page's last withheld and held whole, a row inserted after it",
        n,
        &upgraded(pack, &dir.join("boxed-n"), n, Items::Boxed)?,
        &upgraded(pack, &dir.join("boxed-10n"), 10 * n, Items::Boxed)?,
    );
    let few = moved(pack, &dir.join("moved-n"), n)?;
    let many = moved(pack, &dir.join("moved-10n"), 10 * n)?;
    pass &= refusal(
        ("Stand", "rows listed where they no longer stand"),
        "withheld end rows held whole, then moved offline by index key",
        n,
        &few,
        &many,
    );
    Ok(pass)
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
        pass &= listing("Stand", venue, n, small.venues[at], large.venues[at]);
    }
    pass &= venue(
        "Stand",
        "each page's last row withheld",
        n,
        &withheld(pack, &dir.join("withheld-n"), n)?,
        &withheld(pack, &dir.join("withheld-10n"), 10 * n)?,
    );
    pass &= upgrades(pack, dir, n)?;
    let (few, few_past) = unheld(pack, &dir.join("unheld-n"), n, 2)?;
    let (many, many_past) = unheld(pack, &dir.join("unheld-10n"), 10 * n, 2)?;
    let venue = "pages opened offline";
    pass &= listing("Complete", venue, n, few, many);
    pass &= super::none(
        "Complete",
        &format!("pages past the list's end, {venue}"),
        "pages",
        u64::from(n),
        few_past,
        many_past,
    );
    let (few, few_done) = reloaded(pack, &dir.join("reloaded-n"), n)?;
    let (many, many_done) = reloaded(pack, &dir.join("reloaded-10n"), 10 * n)?;
    let venue = "pages reloaded offline, a row deleted";
    pass &= listing("Complete", venue, n, few, many);
    pass &= super::none(
        "Complete",
        &format!("pages answered done, {venue}"),
        "pages",
        u64::from(n),
        few_done,
        many_done,
    );
    for (held, withheld) in [(0, false), (2, false), (0, true), (2, true)] {
        let few = refused(
            pack,
            &dir.join(format!("refused-{held}-{withheld}-n")),
            n,
            held,
            withheld,
        )?;
        let many = refused(
            pack,
            &dir.join(format!("refused-{held}-{withheld}-10n")),
            10 * n,
            held,
            withheld,
        )?;
        let ends = if withheld {
            ", each page's last row withheld"
        } else {
            ""
        };
        let venue =
            format!("{held} pages held{ends}, then offline ending on a refused insert, online");
        pass &= refusal(("Refused", "refused rows listed"), &venue, n, &few, &many);
    }
    pass &= listing(
        "Taken",
        "pages reloaded offline over a split's half",
        n,
        taken(pack, &dir.join("taken-n"), n)?,
        taken(pack, &dir.join("taken-10n"), 10 * n)?,
    );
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
