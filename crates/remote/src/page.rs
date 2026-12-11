//! docs/spec/sync/pages.yaml, Stateless

use crate::{
    ConvexArgs, RemoteError, RemoteResult,
    codec::Object,
    fields::{Items, Spans},
    pull::{Listed, PullMember, PullPage, PullPart, PullTail},
    sync::{Timestamp, Value},
};

/// docs/spec/sync/pages.yaml, Stateless, Watch
#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    pub function: String,
    pub args: Value,
    /// docs/spec/sync/pages.yaml, Order
    pub after: Option<Value>,
    /// docs/spec/sync/pages.yaml, Stateless, Watch
    pub boundary: Option<Value>,
    /// docs/spec/sync/pages.yaml, Stateless, Watch
    pub end: Option<Value>,
}

impl Open {
    /// docs/spec/sync/pages.yaml, Stateless, Watch
    #[must_use]
    pub fn fields(&self) -> ::value::Object {
        let mut open = Object::default()
            .text("functionName", &self.function)
            .value("args", self.args.clone());
        if let Some(after) = &self.after {
            open = open.value("after", after.clone());
        }
        if let Some(boundary) = &self.boundary {
            open = open.value("boundary", boundary.clone());
        }
        if let Some(Value::Object(end)) = &self.end {
            open = open.value("end", end.get("boundary").cloned().unwrap_or(Value::Null));
        }
        open.fields()
    }
}

/// docs/spec/sync/pages.yaml, Stateless, Watch
#[derive(Debug, Clone, PartialEq)]
pub enum PageRequest {
    Open {
        open: ::value::Object,
    },
    Rerun {
        /// docs/spec/sync/pages.yaml, Watch
        span: ::value::Object,
        /// docs/spec/sync/pages.yaml, Fingerprint
        known: Vec<u8>,
        /// docs/spec/sync/peers.yaml, Scope
        scoped: Vec<storage::RemotePrint>,
    },
}

impl PageRequest {
    /// docs/spec/sync/pages.yaml, Stateless, Watch
    #[must_use]
    pub fn args(&self) -> ConvexArgs {
        let (request, kind) = match self {
            Self::Open { open } => (Object::of(open.clone()), "open"),
            Self::Rerun {
                span,
                known,
                scoped,
            } => (
                Span::scoped(
                    Object::of(span.clone()).value("known", Value::Bytes(known.clone())),
                    scoped,
                ),
                "rerun",
            ),
        };
        request.text("kind", kind).request()
    }
}

/// docs/spec/sync/pages.yaml, Watch, Lean
pub struct PageRead<'a> {
    answer: &'a ::value::Shared,
    read: Result<(Items<'a>, Items<'a>), PageAnswer>,
}

impl<'a> PageRead<'a> {
    pub fn decode(answer: &'a ::value::Shared) -> RemoteResult<Self> {
        let fields = Spans::open(answer.bytes(), "embedded:pull page read")?;
        if let Some(refused) = fields.optional_string("withheld")? {
            let code = fields.string("code")?;
            let refusal = fields.optional_string("refusal")?;
            fields.only(&["withheld", "code", "refusal"])?;
            return Ok(Self {
                answer,
                read: Err(PageAnswer::Withheld {
                    refused,
                    code,
                    refusal,
                }),
            });
        }
        let pages = fields.array("pages")?;
        let spans = fields.array("spans")?;
        fields.only(&["withheld", "pages", "spans"])?;
        Ok(Self {
            answer,
            read: Ok((pages, spans)),
        })
    }

    pub fn stage(self, mint: &mut dyn FnMut() -> String) -> RemoteResult<Vec<PageAnswer>> {
        let (mut pages, spans) = match self.read {
            Ok(read) => read,
            Err(withheld) => return Ok(vec![withheld]),
        };
        let mut answers = Vec::with_capacity(pages.len());
        for registered in spans {
            let Some(answer) = pages
                .next()
                .and_then(|answer| Spans::open(answer, "embedded:pull page answer").ok())
            else {
                return Err(RemoteError::protocol(
                    "embedded:pull read spans do not name the pages read",
                ));
            };
            let page_id = mint();
            let seam = match seam(registered)? {
                Some(seam) => Some(seam),
                None => answer.value("seam")?,
            };
            answers.push(PageAnswer::decode_one(&answer, self.answer, page_id, seam)?);
        }
        Ok(answers)
    }
}

/// docs/spec/sync/pages.yaml, Stateless, Watch
fn seam(registered: &[u8]) -> RemoteResult<Option<Value>> {
    let Ok(page) = Spans::open(registered, "embedded:pull read span") else {
        return Ok(None);
    };
    let named = || page.entries().filter(|(name, _)| *name != "dirty");
    let mut seam = ::value::Object::with_capacity(named().count());
    for (name, value) in named() {
        let value = Value::decode(value).map_err(|_| page.invalid("seam", "a value"))?;
        seam.insert(name, value);
    }
    Ok(Some(Value::Object(seam)))
}

/// docs/spec/sync/pages.yaml, Watch
pub struct Span;

/// docs/spec/fields/feeds.yaml, Tail
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Follows {
    pub field: String,
    pub cursor: Option<storage::Cursor>,
    pub own: Option<String>,
    pub behind: bool,
    pub up_to: Option<i64>,
}

impl Follows {
    fn value(&self) -> Value {
        let cursor = self.cursor.map_or(Value::Null, |cursor| {
            Object::default()
                .value("ts", Value::Int64(cursor.ts))
                .value(
                    "seq",
                    Value::Float64(crate::codec::Number::encode(cursor.seq)),
                )
                .finish()
        });
        let mut entry = Object::default()
            .text("field", &self.field)
            .value("cursor", cursor);
        if let Some(own) = &self.own {
            entry = entry.text("own", own);
        }
        if self.behind {
            entry = entry.value("behind", Value::Boolean(true));
        }
        if let Some(up_to) = self.up_to {
            entry = entry.value("upTo", Value::Int64(up_to));
        }
        entry.finish()
    }
}

/// docs/spec/sync/pages.yaml, Stateless, Watch
#[derive(Debug, Clone, PartialEq)]
pub enum Spanned {
    Rows(Box<PageAnswer>),
    Holds,
    Split,
    Refused(Box<PageAnswer>),
}

impl Span {
    /// docs/spec/sync/pages.yaml, Watch
    #[must_use]
    pub fn rows(
        seam: &::value::Object,
        known: Vec<u8>,
        (result, owed, since): (Option<&str>, bool, Option<i64>),
        follows: &[Follows],
        withholds: Option<[u8; 12]>,
        scoped: &[storage::RemotePrint],
    ) -> ConvexArgs {
        let mut rows = Self::scoped(
            Object::of(seam.clone())
                .text("kind", "rows")
                .value("known", Value::Bytes(known)),
            scoped,
        );
        if let Some(withholds) = withholds {
            rows = rows.value("withholds", Value::Bytes(withholds.to_vec()));
        }
        if let Some(result) = result {
            rows = rows.text("result", result);
        }
        if owed {
            rows = rows.value("owed", Value::Boolean(true));
        }
        if let Some(since) = since {
            rows = rows.value("since", Value::Int64(since));
        }
        if !follows.is_empty() {
            let follows = follows.iter().map(Follows::value).collect();
            rows = rows.value("follows", Value::Array(follows));
        }
        rows.request()
    }

    /// docs/spec/sync/pages.yaml, Stateless, Watch
    pub fn fetched(
        answer: &::value::Shared,
        page_id: &str,
        held: &std::sync::Arc<[storage::RemotePrint]>,
    ) -> RemoteResult<Spanned> {
        let fields = match Self::other(answer, page_id, "embedded:pull rows")? {
            Ok(spanned) => return Ok(spanned),
            Err(fields) => fields,
        };
        fields.only(&[
            "split",
            "holds",
            "fingerprints",
            "tails",
            "seam",
            "changes",
            "files",
            "result",
            "resultRows",
            "resultKeys",
            "resultItems",
            "withheld",
            "resultHash",
            "withholds",
            "rooms",
        ])?;
        let mut prints = Self::prints(&fields)?;
        if fields.present("withholds").is_some() {
            let named = fields.bytes("withholds")?;
            if Self::withholds(held).as_ref().map(<[u8; 12]>::as_slice) != Some(named.as_slice()) {
                return Err(unwithheld());
            }
            prints.extend(Self::withheld(held).flat_map(|row| row.print));
        }
        let tails = match fields.optional_array("tails")? {
            None => Vec::new(),
            Some(tails) => tails
                .map(PullTail::decode)
                .collect::<RemoteResult<Vec<_>>>()?,
        };
        let seam = fields.value("seam")?;
        let mut page = PullPage::fields(&fields, answer, Listed::Prints(prints, held), seam)?;
        page.tails = tails;
        Ok(Spanned::Rows(Box::new(PageAnswer::Rows {
            page_id: page_id.to_owned(),
            page,
        })))
    }

    /// docs/spec/sync/peers.yaml, Scope
    fn scoped(request: Object, scoped: &[storage::RemotePrint]) -> Object {
        if scoped.is_empty() {
            return request;
        }
        let rows = scoped
            .iter()
            .map(|row| {
                Object::default()
                    .text("table", &row.table)
                    .text("rowId", &row.id)
                    .finish()
            })
            .collect();
        request.value("scoped", Value::Array(rows))
    }

    /// docs/spec/sync/pages.yaml, Withholds
    #[must_use]
    pub fn withholds(held: &[storage::RemotePrint]) -> Option<[u8; 12]> {
        let mut count = 0_u32;
        let mut sum = 0_u64;
        for row in Self::withheld(held) {
            count = count.wrapping_add(1);
            sum = sum.wrapping_add(u64::from_be_bytes(row.print));
        }
        if count == 0 {
            return None;
        }
        let mut withholds = [0_u8; 12];
        for (slot, byte) in withholds
            .iter_mut()
            .zip(count.to_be_bytes().into_iter().chain(sum.to_be_bytes()))
        {
            *slot = byte;
        }
        Some(withholds)
    }

    /// docs/spec/sync/pages.yaml, Fingerprint
    fn withheld(held: &[storage::RemotePrint]) -> impl Iterator<Item = &storage::RemotePrint> {
        held.iter()
            .filter(|row| storage::Fingerprint::withheld(&row.table, &row.id).print == row.print)
    }

    fn prints(fields: &Spans<'_>) -> RemoteResult<Vec<u8>> {
        let prints = fields.bytes("fingerprints")?;
        if prints.len() % 8 != 0 {
            return Err(fields.invalid("fingerprints", "8 bytes a row"));
        }
        Ok(prints)
    }

    /// docs/spec/sync/pages.yaml, Stateless, Watch
    fn other<'a>(
        answer: &'a ::value::Shared,
        page_id: &str,
        what: &'static str,
    ) -> RemoteResult<Result<Spanned, Spans<'a>>> {
        let fields = Spans::open(answer.bytes(), what)?;
        if fields.present("refused").is_some() {
            let refused = Spans::open(answer.bytes(), "embedded:pull page answer")?;
            let seam = refused.value("seam")?;
            return PageAnswer::decode_one(&refused, answer, page_id.to_owned(), seam)
                .map(|answer| Ok(Spanned::Refused(Box::new(answer))));
        }
        if fields.optional_boolean("split")? == Some(true) {
            fields.only(&["split"])?;
            return Ok(Ok(Spanned::Split));
        }
        if fields.optional_boolean("holds")? == Some(true) {
            fields.only(&["split", "holds"])?;
            return Ok(Ok(Spanned::Holds));
        }
        Ok(Err(fields))
    }
}

/// docs/spec/sync/pages.yaml, Watch, Fingerprint
#[derive(Debug, Clone, PartialEq)]
pub enum PageAnswer {
    /// docs/spec/sync/pages.yaml, Fingerprint
    Rows { page_id: String, page: PullPage },
    /// docs/spec/sync/pages.yaml, Stateless, Watch
    Remnant {
        page_id: String,
        seam: Option<Value>,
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
    /// docs/spec/sync/pages.yaml, Watch, Fingerprint
    #[must_use]
    pub fn at(mut self, snapshot: Option<Timestamp>) -> Self {
        if let Self::Rows { page, .. } = &mut self {
            page.read_at = snapshot;
        }
        self
    }

    /// docs/spec/sync/pages.yaml, Watch, Fingerprint
    #[must_use]
    pub const fn stands(&self) -> bool {
        matches!(
            self,
            Self::Rows {
                page: PullPage {
                    result: Some(PullPart::Stands),
                    ..
                },
                ..
            }
        )
    }

    #[must_use]
    pub fn page_id(&self) -> &str {
        match self {
            Self::Rows { page_id, .. }
            | Self::Remnant { page_id, .. }
            | Self::Refused { page_id, .. } => page_id,
            Self::Withheld { .. } => "",
        }
    }

    /// docs/spec/sync/pages.yaml, Watch, Lean
    fn decode_one(
        fields: &Spans<'_>,
        answer: &::value::Shared,
        page_id: String,
        seam: Option<Value>,
    ) -> RemoteResult<Self> {
        if fields.present("pending") == Some(&[::value::Tag::TRUE]) {
            fields.only(&["pageId", "seam", "pending"])?;
            return Ok(Self::Remnant { page_id, seam });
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
            fields.only(&["pageId", "refused", "code", "refusal", "data", "seam"])?;
            return Ok(Self::Refused {
                page_id,
                refused,
                code,
                refusal,
                data,
                seam,
            });
        }
        fields.only(&[
            "pageId",
            "seam",
            "members",
            "changes",
            "files",
            "result",
            "resultRows",
            "resultKeys",
            "resultItems",
            "withheld",
            "resultHash",
            "rooms",
        ])?;
        let members = fields
            .present("members")
            .map(|_| fields.pages("members").and_then(PullMember::decode_all))
            .transpose()?;
        let page = PullPage::fields(fields, answer, Listed::Members(members), seam)?;
        Ok(Self::Rows { page_id, page })
    }
}

/// docs/spec/sync/pages.yaml, Withholds
#[cold]
#[optimize(size)]
#[inline(never)]
fn unwithheld() -> RemoteError {
    RemoteError::Storage(storage::StorageError::Desync {
        table: "withholds".to_owned(),
        row_id: String::new(),
        lacks: "held withheld rows",
    })
}
