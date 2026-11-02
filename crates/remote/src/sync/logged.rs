use std::collections::BTreeMap;

use storage::json::{Json, Raw};
use storage::{WIRE_ENDPOINT_PAGE, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH, WIRE_RECORD_TAG};

use super::{LogLinesMessage, QueryId, SerializedArgs, SessionRequestSeqNumber, UdfPath};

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

    /// The lines of a read that opens `opens`, each under the open whose run wrote it.
    #[must_use]
    pub fn opened(self, opens: &[(String, String)]) -> Vec<Named> {
        let mut grouped: Vec<Named> = Vec::new();
        for line in self.lines {
            let Some((index, line)) = Self::untagged(&line) else {
                continue;
            };
            let Some((function, key)) = index.parse::<usize>().ok().and_then(|at| opens.get(at))
            else {
                continue;
            };
            match grouped
                .iter_mut()
                .find(|named| named.page.as_deref() == Some(key.as_str()))
            {
                Some(named) => named.logged.lines.push(line),
                None => grouped.push(Named {
                    logged: Logged {
                        function: self.function,
                        path: function.clone(),
                        lines: vec![line],
                    },
                    mutation: None,
                    page: Some(key.clone()),
                }),
            }
        }
        grouped
    }

    /// Names the lines: a call's own path, or for a protocol call the application functions its
    /// request carries. A batch's lines go to the record that wrote each, `page` names the
    /// function and retained result of a held page.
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
        if ![WIRE_ENDPOINT_PAGE, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH].contains(&path) {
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
        let mut grouped: Vec<Named> = Vec::new();
        let mut rest = Vec::new();
        for line in self.lines {
            let Some((id, line)) = Self::untagged(&line) else {
                rest.push(line);
                continue;
            };
            let Some((_, function)) = request.records.iter().find(|(held, _)| *held == id) else {
                rest.push(line);
                continue;
            };
            match grouped
                .iter_mut()
                .find(|named| named.mutation.as_deref() == Some(id))
            {
                Some(named) => named.logged.lines.push(line),
                None => grouped.push(Named {
                    logged: Logged {
                        function: self.function,
                        path: function.clone(),
                        lines: vec![line],
                    },
                    mutation: Some(id.to_owned()),
                    page: None,
                }),
            }
        }
        if !rest.is_empty() {
            grouped.push(whole(request.functions.join(", "), None, rest));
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
            let rest = rest.strip_prefix(' ').unwrap_or(rest);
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
        named.function(&request);
        for key in ["records", "opens"] {
            let Some(entries) = request.get(key) else {
                continue;
            };
            for entry in storage::json::array(entries.get()).ok()? {
                let entry = storage::json::object(entry.get()).ok()?;
                named.function(&entry);
                if let (Some(function), Some(id)) = (
                    Self::string(&entry, "functionName"),
                    Self::string(&entry, "randomSeed"),
                ) {
                    named.records.push((id, function));
                }
            }
        }
        Some(named)
    }

    fn function(&mut self, object: &BTreeMap<String, &Raw>) {
        if let Some(name) = Self::string(object, "functionName") {
            if !self.functions.contains(&name) {
                self.functions.push(name);
            }
        }
    }

    fn string(object: &BTreeMap<String, &Raw>, key: &str) -> Option<String> {
        match storage::json::read(object.get(key)?.get()) {
            Ok(Json::String(text)) => Some(text),
            _ => None,
        }
    }
}
