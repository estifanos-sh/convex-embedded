use std::collections::BTreeMap;

use storage::json::{Json, Raw};
use storage::{WIRE_ENDPOINT_PAGE, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH};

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

/// The tag the deployment puts first on each line a replayed record's run writes, followed by the
/// record's mutation id (docs/spec/sync/hosted.yaml, Logs).
pub const RECORD_TAG: &str = "embedded-record:";

/// The console output of one answer, before it is named by what the call carried.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    pub function: Function,
    pub asked: Asked,
    path: UdfPath,
    args: SerializedArgs,
    lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    pub logged: Logged,
    pub mutation: Option<String>,
    pub application: Option<String>,
}

impl Heard {
    pub(crate) fn new(
        function: Function,
        asked: Asked,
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
            path: path.clone(),
            args: args.clone(),
            lines: lines.0,
        })
    }

    #[must_use]
    pub fn held(self, function: String) -> Named {
        Named {
            logged: Logged {
                function: self.function,
                path: function.clone(),
                lines: self.lines,
            },
            mutation: None,
            application: Some(function),
        }
    }

    /// Names the lines: a call's own path, or for a protocol call the application functions its
    /// request carries. A batch's lines go to the record that wrote each, `page` names the
    /// function of a held page.
    #[must_use]
    pub fn named(self, page: &dyn Fn(&str) -> Option<String>) -> Vec<Named> {
        let path = self.path.get();
        let whole = |path: String, application: Option<String>, lines| Named {
            logged: Logged {
                function: self.function,
                path,
                lines,
            },
            mutation: None,
            application,
        };
        if ![WIRE_ENDPOINT_PAGE, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH].contains(&path) {
            return vec![whole(path.to_owned(), None, self.lines)];
        }
        let mut text = String::with_capacity(self.args.len());
        self.args.write(&mut text);
        let Some(request) = Request::read(&text) else {
            return vec![whole(path.to_owned(), None, self.lines)];
        };
        if let Some(function) = request.page.as_deref().and_then(page) {
            return vec![whole(function.clone(), Some(function), self.lines)];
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
                    application: None,
                }),
            }
        }
        if !rest.is_empty() {
            grouped.push(whole(request.functions.join(", "), None, rest));
        }
        grouped
    }

    fn untagged(line: &str) -> Option<(&str, String)> {
        let (level, tagged) = line.split_once("] '")?;
        let (id, rest) = tagged.strip_prefix(RECORD_TAG)?.split_once('\'')?;
        Some((
            id,
            format!("{level}] {}", rest.strip_prefix(' ').unwrap_or(rest)),
        ))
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
