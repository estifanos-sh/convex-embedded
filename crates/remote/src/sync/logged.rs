use std::collections::BTreeMap;

use storage::json::{Json, Raw};
use storage::{WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH, WIRE_RECORD_TAG};

use super::{LogLinesMessage, QueryId, SerializedArgs, SessionRequestSeqNumber, UdfPath};
use crate::push::{SENT_FUNCTION, SENT_SEED};

/// The kind of function whose answer carried the lines: Convex's `Q`, `M` and `A`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    Query,
    Mutation,
    Action,
}

/// The console output of one answer under the function it is printed for
/// (docs/spec/sync/hosted.yaml, Logs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Logged {
    pub function: Function,
    pub path: String,
    pub lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Request(SessionRequestSeqNumber),
    Query(QueryId),
}

/// The console output of one answer, before it is named by what the call carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    pub function: Function,
    pub asked: Asked,
    /// Whether the query's subscription had answered before this answer.
    pub again: bool,
    path: UdfPath,
    args: SerializedArgs,
    lines: Vec<String>,
}

/// Lines named for the client that prints them: a replayed record's by its mutation, a held
/// page's by the retained result its watches answer into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub logged: Logged,
    pub mutation: Option<String>,
    pub page: Option<String>,
}

impl Heard {
    pub(crate) fn new(
        function: Function,
        asked: Asked,
        again: bool,
        path: &UdfPath,
        args: &SerializedArgs,
        lines: LogLinesMessage,
    ) -> Option<Self> {
        if lines.0.is_empty() {
            return None;
        }
        Some(Self {
            function,
            asked,
            again,
            path: path.clone(),
            args: args.clone(),
            lines: lines.0,
        })
    }

    #[must_use]
    pub fn lines(&self) -> &[String] {
        &self.lines
    }

    /// The lines of a held page that runs `function` into the retained result `key`.
    #[must_use]
    pub fn held(self, (function, key): (String, String)) -> Named {
        Named {
            logged: Logged {
                function: self.function,
                path: function,
                lines: self.lines,
            },
            mutation: None,
            page: Some(key),
        }
    }

    /// Names the lines: a call's own path, or for a protocol call the application functions its
    /// request carries. A batch's lines go to the record that wrote each, a line no record's tag
    /// names (Convex's own: its log overflow notice, a limit's warning) to the record whose line
    /// it follows, or the batch's first, as Convex's client prints every line of its call
    /// (docs/spec/sync/hosted.yaml, Logs); `page` names the function and retained result of a
    /// held page.
    #[must_use]
    pub fn named(self, page: &dyn Fn(&str) -> Option<(String, String)>) -> Vec<Named> {
        let path = self.path.get();
        let whole = |path: String, page: Option<String>, lines| Named {
            logged: Logged {
                function: self.function,
                path,
                lines,
            },
            mutation: None,
            page,
        };
        if ![WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH].contains(&path) {
            return vec![whole(path.to_owned(), None, self.lines)];
        }
        let mut text = String::with_capacity(self.args.len());
        self.args.write(&mut text);
        let Some(request) = Request::read(&text) else {
            return vec![whole(path.to_owned(), None, self.lines)];
        };
        if let Some((function, key)) = request.page.as_deref().and_then(page) {
            return vec![whole(function, Some(key), self.lines)];
        }
        if request.records.is_empty() {
            let path = match request.functions.as_slice() {
                [] => path.to_owned(),
                names => names.join(", "),
            };
            return vec![whole(path, None, self.lines)];
        }
        let kind = self.function;
        let record = |(id, function): &(String, String)| Named {
            logged: Logged {
                function: kind,
                path: function.clone(),
                lines: Vec::new(),
            },
            mutation: Some(id.clone()),
            page: None,
        };
        let mut grouped: Vec<Named> = Vec::new();
        let mut lead = Vec::new();
        let mut last: Option<usize> = None;
        for line in self.lines {
            let tagged = Self::untagged(&line).and_then(|(id, plain)| {
                request
                    .records
                    .iter()
                    .find(|(held, _)| *held == id)
                    .map(|sent| (sent, plain))
            });
            let Some((sent, line)) = tagged else {
                match last.and_then(|at| grouped.get_mut(at)) {
                    Some(named) => named.logged.lines.push(line),
                    None => lead.push(line),
                }
                continue;
            };
            let at = grouped
                .iter()
                .position(|named| named.mutation.as_ref() == Some(&sent.0))
                .unwrap_or_else(|| {
                    grouped.push(record(sent));
                    grouped.len() - 1
                });
            if let Some(named) = grouped.get_mut(at) {
                named.logged.lines.push(line);
            }
            last = Some(at);
        }
        if let Some(first) = request.records.first().filter(|_| !lead.is_empty()) {
            if let Some(named) = grouped
                .iter_mut()
                .find(|named| named.mutation.as_ref() == Some(&first.0))
            {
                lead.append(&mut named.logged.lines);
                named.logged.lines = lead;
            } else {
                let mut named = record(first);
                named.logged.lines = lead;
                grouped.insert(0, named);
            }
        }
        grouped
    }

    /// The run a line names and the line as Convex prints it: the tag leads the message, or
    /// the label of a timer warning (`Timer '...' already exists`).
    fn untagged(line: &str) -> Option<(&str, String)> {
        let (level, message) = line.split_once("] ")?;
        ["", "Timer '"].into_iter().find_map(|lead| {
            let tagged = message.strip_prefix(lead)?.strip_prefix('\'')?;
            let (id, rest) = tagged.strip_prefix(WIRE_RECORD_TAG)?.split_once('\'')?;
            let rest = rest.trim_prefix(' ');
            Some((id, format!("{level}] {lead}{rest}")))
        })
    }
}

struct Request {
    functions: Vec<String>,
    records: Vec<(String, String)>,
    page: Option<String>,
}

impl Request {
    fn read(text: &str) -> Option<Self> {
        let call = storage::json::array(text).ok()?;
        let outer = storage::json::object(call.first()?.get()).ok()?;
        let request = storage::json::object(outer.get("request")?.get()).ok()?;
        let mut named = Self {
            functions: Vec::new(),
            records: Vec::new(),
            page: Self::string(&request, "pageId"),
        };
        named.function(&request, "functionName");
        if let Some(opens) = request.get("opens") {
            for open in storage::json::array(opens.get()).ok()? {
                named.function(&storage::json::object(open.get()).ok()?, "functionName");
            }
        }
        if let Some(records) = request.get("records") {
            for record in storage::json::array(records.get()).ok()? {
                let record = storage::json::object(record.get()).ok()?;
                named.function(&record, SENT_FUNCTION);
                if let (Some(function), Some(id)) = (
                    Self::string(&record, SENT_FUNCTION),
                    Self::string(&record, SENT_SEED),
                ) {
                    named.records.push((id, function));
                }
            }
        }
        Some(named)
    }

    fn function(&mut self, object: &BTreeMap<String, &Raw>, key: &str) {
        if let Some(name) = Self::string(object, key)
            && !self.functions.contains(&name)
        {
            self.functions.push(name);
        }
    }

    fn string(object: &BTreeMap<String, &Raw>, key: &str) -> Option<String> {
        match storage::json::read(object.get(key)?.get()) {
            Ok(Json::String(text)) => Some(text),
            _ => None,
        }
    }
}
