use std::collections::BTreeMap;

use storage::json::{Json, Raw};
use storage::{WIRE_ENDPOINT_PUSH, WIRE_RECORD_TAG};

use super::{LogLinesMessage, QueryId, SerializedArgs, SessionRequestSeqNumber, UdfPath};
use crate::protocol::WRITE_MODULE;

/// docs/spec/sync/hosted.yaml, Logs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Function {
    Query,
    Mutation,
    Action,
}

/// docs/spec/sync/hosted.yaml, Logs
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

/// docs/spec/sync/hosted.yaml, Logs
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heard {
    pub function: Function,
    pub asked: Asked,
    /// docs/spec/sync/hosted.yaml, Logs
    pub again: bool,
    path: UdfPath,
    args: SerializedArgs,
    lines: Vec<String>,
}

/// docs/spec/sync/hosted.yaml, Logs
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

    /// docs/spec/sync/hosted.yaml, Logs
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

    /// docs/spec/sync/hosted.yaml, Logs
    #[must_use]
    pub fn named(self, page: &dyn Fn(&str) -> Option<(String, String)>) -> Vec<Named> {
        let path = self.path.get();
        let mut text = String::with_capacity(self.args.len());
        self.args.write(&mut text);
        let whole = |path: String, mutation: Option<String>, page: Option<String>, lines| Named {
            logged: Logged {
                function: self.function,
                path,
                lines,
            },
            mutation,
            page,
        };
        if let Some(function) = path
            .strip_prefix(WRITE_MODULE)
            .and_then(|path| path.strip_prefix('/'))
        {
            let lines = self
                .lines
                .into_iter()
                .map(|line| {
                    let plain = Self::untagged(&line).map(|(_, plain)| plain);
                    plain.unwrap_or(line)
                })
                .collect();
            return vec![whole(
                function.to_owned(),
                Request::seed(&text),
                None,
                lines,
            )];
        }
        if path != WIRE_ENDPOINT_PUSH {
            return vec![whole(path.to_owned(), None, None, self.lines)];
        }
        let Some(request) = Request::read(&text) else {
            return vec![whole(path.to_owned(), None, None, self.lines)];
        };
        if let Some((function, key)) = request.page.as_deref().and_then(page) {
            return vec![whole(function, None, Some(key), self.lines)];
        }
        let path = match request.functions.as_slice() {
            [] => path.to_owned(),
            names => names.join(", "),
        };
        vec![whole(path, None, None, self.lines)]
    }

    /// docs/spec/sync/hosted.yaml, Logs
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
    page: Option<String>,
}

impl Request {
    fn read(text: &str) -> Option<Self> {
        let call = storage::json::array(text).ok()?;
        let outer = storage::json::object(call.first()?.get()).ok()?;
        let request = storage::json::object(outer.get("request")?.get()).ok()?;
        let mut named = Self {
            functions: Vec::new(),
            page: Self::string(&request, "pageId"),
        };
        named.function(&request, "functionName");
        if let Some(opens) = request.get("opens") {
            for open in storage::json::array(opens.get()).ok()? {
                named.function(&storage::json::object(open.get()).ok()?, "functionName");
            }
        }
        Some(named)
    }

    /// docs/spec/sync/push.yaml, Sent
    fn seed(text: &str) -> Option<String> {
        let call = storage::json::array(text).ok()?;
        let outer = storage::json::object(call.first()?.get()).ok()?;
        let write = storage::json::object(outer.get("embeddedWrite")?.get()).ok()?;
        let push = storage::json::object(write.get("push")?.get()).ok()?;
        let record = storage::json::object(push.get("record")?.get()).ok()?;
        Self::string(&record, "seed")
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
