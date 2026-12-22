//! docs/spec/sync/pages.yaml, Stateless

use crate::{
    ConvexArgs, RemoteError, RemoteResult,
    codec::Object,
    config::RemoteFunction,
    fields::Spans,
    pull::PullPage,
    sync::{Timestamp, Value},
};

/// docs/spec/sync/pages.yaml, Watch; docs/spec/sync/peers.yaml, Scope
#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    pub function: String,
    pub args: Value,
    pub scoped: Vec<storage::RemotePrint>,
    /// docs/spec/queries/pagination.yaml, Grown
    pub prefix: Option<String>,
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
        if let Some(prefix) = &self.prefix {
            open = open.text("prefix", prefix);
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
    /// docs/spec/queries/pagination.yaml, Grown
    Split {
        page_id: String,
        page: PullPage,
        rows: u64,
        prefixes: Vec<String>,
    },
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
            "splitRows",
            "splitPrefixes",
            "splitWithin",
            "resultHash",
        ])?;
        let split = (
            fields.optional_count("splitRows")?,
            fields.optional_array("splitPrefixes")?,
        );
        let page = PullPage::fields(&fields, answer, Some(seam))?;
        match split {
            (Some(rows), Some(prefixes)) => Ok(Self::Split {
                page_id,
                page,
                rows,
                prefixes: crate::pull::strings(Some(prefixes), "a split prefix must be text")?,
            }),
            (None, None) => Ok(Self::Rows { page_id, page }),
            _ => Err(RemoteError::protocol(
                "a split answer names its rows and their prefixes together",
            )),
        }
    }

    /// docs/spec/sync/pages.yaml, Watch, Fingerprint
    #[must_use]
    pub fn at(mut self, snapshot: Option<Timestamp>) -> Self {
        if let Self::Rows { page, .. } | Self::Split { page, .. } = &mut self {
            page.read_at = snapshot;
        }
        self
    }

    #[must_use]
    pub fn page_id(&self) -> &str {
        match self {
            Self::Rows { page_id, .. }
            | Self::Split { page_id, .. }
            | Self::Refused { page_id, .. } => page_id,
            Self::Withheld { .. } => "",
        }
    }
}
