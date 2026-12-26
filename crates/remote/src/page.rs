//! docs/spec/sync/pages.yaml, Stateless

use crate::{
    ConvexArgs, RemoteError, RemoteResult,
    codec::Object,
    config::RemoteFunction,
    fields::Spans,
    held::{Page, Version},
    pull::PullPage,
    sync::{Timestamp, Value},
};

/// docs/spec/sync/pages.yaml, Abreast
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text {
    pub table: Box<str>,
    pub row: Box<str>,
    pub name: Box<str>,
    pub version: Option<Version>,
    /// docs/spec/fields/log.yaml, Reseeded
    pub adopted: bool,
    pub pair: Option<Page>,
}

/// docs/spec/sync/pages.yaml, Abreast
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Named {
    pub writer: Option<String>,
    pub members: Vec<String>,
    pub texts: Vec<Text>,
    sorted: Vec<u32>,
}

impl Named {
    #[must_use]
    pub fn new(writer: Option<String>, members: Vec<String>, texts: Vec<Text>) -> Self {
        let mut sorted: Vec<u32> = (0..u32::try_from(texts.len()).unwrap_or(u32::MAX)).collect();
        sorted.sort_unstable_by_key(|at| texts.get(*at as usize).map(Text::key));
        Self {
            writer,
            members,
            texts,
            sorted,
        }
    }

    /// docs/spec/sync/pages.yaml, Abreast
    #[must_use]
    pub fn text(&self, table: &str, row: &str, name: &str) -> Option<&Text> {
        let at = self
            .sorted
            .binary_search_by(|at| {
                self.texts
                    .get(*at as usize)
                    .map(Text::key)
                    .cmp(&Some((table, row, name)))
            })
            .ok()?;
        self.texts.get(*self.sorted.get(at)? as usize)
    }

    /// docs/spec/sync/pages.yaml, Abreast
    #[must_use]
    pub fn serves(&self, now: &Self) -> bool {
        self.writer == now.writer
            && self.texts.len() == now.texts.len()
            && now
                .members
                .iter()
                .all(|member| self.members.binary_search(member).is_ok())
            && now.texts.iter().all(|held| {
                self.text(&held.table, &held.row, &held.name)
                    .is_some_and(|named| {
                        (named.pair.is_none() || held.pair.is_some())
                            && match (held.version, named.version) {
                                (None, None) => true,
                                (Some(at), Some(since)) => {
                                    (at == since && held.adopted == named.adopted)
                                        || (!held.adopted
                                            && !named.adopted
                                            && since.counter <= at.counter)
                                }
                                _ => false,
                            }
                    })
            })
    }

    fn value(&self) -> Value {
        let texts = self
            .texts
            .iter()
            .map(|text| {
                let mut named = Object::default()
                    .text("table", &text.table)
                    .text("rowId", &text.row)
                    .text("name", &text.name);
                if let Some(version) = text.version {
                    named = named.value("version", crate::push::version(version));
                }
                if text.adopted {
                    named = named.value("adopted", Value::Boolean(true));
                }
                if let Some(pair) = text.pair {
                    let mut row =
                        Object::default().text("digest", &format!("{:032x}", pair.digest));
                    if let Some(version) = pair.row {
                        row = row.value("version", crate::push::version(version));
                    }
                    named = named.value("row", row.finish());
                }
                named.finish()
            })
            .collect();
        let members = self
            .members
            .iter()
            .map(|member| Value::String(member.clone()))
            .collect();
        let mut named = Object::default()
            .value("members", Value::Array(members))
            .value("texts", Value::Array(texts));
        if let Some(writer) = &self.writer {
            named = named.text("writer", writer);
        }
        named.finish()
    }
}

impl Text {
    fn key(&self) -> (&str, &str, &str) {
        (&self.table, &self.row, &self.name)
    }
}

/// docs/spec/sync/pages.yaml, Watch; docs/spec/sync/peers.yaml, Scope
#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    pub function: String,
    pub args: Value,
    pub scoped: Vec<storage::RemotePrint>,
    /// docs/spec/sync/pages.yaml, Known
    pub known: Vec<u8>,
    /// docs/spec/sync/pages.yaml, Abreast
    pub named: Option<std::sync::Arc<Named>>,
}

impl Open {
    /// docs/spec/sync/pages.yaml, Transport
    pub(crate) fn read(&self) -> RemoteResult<(RemoteFunction, ConvexArgs)> {
        let mut open = Object::default()
            .text("functionName", &self.function)
            .value("args", self.args.clone())
            .text("kind", "open");
        if !self.scoped.is_empty() {
            let rows = self
                .scoped
                .iter()
                .map(|row| {
                    Object::default()
                        .text("table", &row.table)
                        .text("rowId", &row.id)
                        .finish()
                })
                .collect();
            open = open.value("scoped", Value::Array(rows));
        }
        if !self.known.is_empty() {
            open = open.value("known", Value::Bytes(self.known.clone()));
        }
        if let Some(named) = &self.named {
            open = open.value("named", named.value());
        }
        open.read("functionName")
    }

    /// docs/spec/sync/pages.yaml, Watch
    #[must_use]
    pub fn seam(&self) -> Value {
        Object::default()
            .text("query", &self.function)
            .value("args", self.args.clone())
            .finish()
    }
}

/// docs/spec/sync/pages.yaml, Watch, Withheld
#[derive(Debug, Clone, PartialEq)]
pub enum PageAnswer {
    /// docs/spec/sync/pages.yaml, Fingerprint
    Rows { page_id: String, page: PullPage },
    Withheld {
        refused: String,
        code: String,
        refusal: Option<String>,
    },
    /// docs/spec/queries/watches.yaml, Refused
    Refused {
        page_id: String,
        refused: String,
        /// docs/spec/queries/watches.yaml, Refused
        code: Option<String>,
        refusal: Option<String>,
        /// docs/spec/queries/watches.yaml, Refused; docs/spec/errors/redaction.yaml, Data
        data: Option<Value>,
        seam: Option<Value>,
    },
}

impl PageAnswer {
    /// docs/spec/sync/pages.yaml, Stateless, Withheld
    pub fn decode(answer: &::value::Shared, page_id: String, seam: Value) -> RemoteResult<Self> {
        let fields = Spans::open(answer.bytes(), "embedded:pull page answer")?;
        if fields.optional("code").is_some() && fields.optional("refused").is_none() {
            let refused = fields.string("withheld")?;
            let code = fields.string("code")?;
            let refusal = fields.optional_string("refusal")?;
            fields.only(&["withheld", "code", "refusal"])?;
            return Ok(Self::Withheld {
                refused,
                code,
                refusal,
            });
        }
        if fields.optional("refused").is_some() {
            let Ok(Some(refused)) = fields.optional_string("refused") else {
                return Err(RemoteError::protocol("embedded:pull refusal must be text"));
            };
            let code = fields.optional_string("code")?;
            let refusal = fields.optional_string("refusal")?;
            let data = fields
                .optional_string("data")?
                .map(|data| {
                    storage::json::value(&data)
                        .map_err(|error| RemoteError::protocol(&error.to_string()))
                })
                .transpose()?;
            fields.only(&["refused", "code", "refusal", "data"])?;
            return Ok(Self::Refused {
                page_id,
                refused,
                code,
                refusal,
                data,
                seam: Some(seam),
            });
        }
        fields.only(&[
            "changes",
            "files",
            "result",
            "resultRows",
            "resultKeys",
            "resultItems",
            "withheld",
            "upTo",
        ])?;
        Ok(Self::Rows {
            page_id,
            page: PullPage::fields(&fields, answer, Some(seam))?,
        })
    }

    /// docs/spec/sync/pages.yaml, Watch, Fingerprint
    #[must_use]
    pub fn at(mut self, snapshot: Option<Timestamp>) -> Self {
        if let Self::Rows { page, .. } = &mut self {
            page.read_at = snapshot;
        }
        self
    }

    /// docs/spec/sync/pages.yaml, Abreast
    #[must_use]
    pub fn under(mut self, named: Option<&Named>) -> Self {
        if let (Self::Rows { page, .. }, Some(named)) = (&mut self, named) {
            for text in &mut page.texts {
                text.named = named
                    .text(&text.table, &text.row, &text.name)
                    .map(|named| (named.version, named.adopted));
            }
        }
        self
    }

    /// docs/spec/sync/pages.yaml, Restated
    #[must_use]
    pub(crate) fn subscribed(mut self, subscription: crate::Subscribed) -> Self {
        if let Self::Rows { page, .. } = &mut self {
            for text in &mut page.texts {
                text.subscription = subscription;
            }
        }
        self
    }

    #[must_use]
    pub fn page_id(&self) -> &str {
        match self {
            Self::Rows { page_id, .. } | Self::Refused { page_id, .. } => page_id,
            Self::Withheld { .. } => "",
        }
    }
}
