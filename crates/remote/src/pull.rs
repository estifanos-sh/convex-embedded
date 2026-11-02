use std::collections::BTreeMap;

use storage::{RowChange, RowChangeOp};
use value::{Domain, Hasher, Hex};

use crate::{fields::Fields, sync::Value, RemoteError, RemoteResult};

/// One authoritative app-row change returned by the retained pull query.
#[derive(Debug, Clone, PartialEq)]
pub struct PullChange {
    pub row: RowChange,
    pub plain_hash: String,
    /// The row's member hash (docs/spec/sync/pages.yaml, Hash), which the `ack` names it by; None
    /// for a row with neither manifest nor files, whose member hash is `plain_hash`.
    pub hash: Option<String>,
    /// The hosted files the row names.
    pub files: Vec<String>,
    /// The id the replica that inserted the row minted for it: the local id a pulling replica
    /// adopts, so an id inside a collaborative value names the row on every replica alike.
    pub lineage: Option<String>,
}

impl PullChange {
    /// docs/spec/sync/pages.yaml, Lean
    fn decode(
        value: Value,
        plain_hash: String,
        hash: Option<String>,
    ) -> RemoteResult<(Self, Vec<PullMerge>)> {
        let mut wire = Fields::open(value, "pull change")?;
        let table = wire.string("table")?;
        let row_id = wire.string("rowId")?;
        let Value::Object(mut fields) = wire.required("fields")? else {
            return Err(wire.invalid("fields", "an object"));
        };
        fields.insert("_id".to_owned(), Value::String(row_id.clone()));
        let hash = hash.filter(|hash| *hash != plain_hash);
        let lineage = wire.optional_string("lineage")?;
        let merge = match wire.optional("merge") {
            None => Vec::new(),
            Some(Value::Array(merge)) => each(merge, |manifest| {
                PullMerge::decode(manifest, &table, &row_id, lineage.as_deref())
            })?,
            Some(_) => return Err(wire.invalid("merge", "an array")),
        };
        let change = Self {
            row: RowChange {
                op: RowChangeOp::Write,
                table,
                id: row_id,
                row: Some(Value::Object(fields)),
            },
            plain_hash,
            hash,
            files: match wire.optional("files") {
                None => Vec::new(),
                Some(Value::Array(files)) => each(files, |file| match file {
                    Value::String(file) => Ok(file),
                    _ => Err(RemoteError::protocol("a row's files must be strings")),
                })?,
                Some(_) => return Err(wire.invalid("files", "an array")),
            },
            lineage,
        };
        Ok((change, merge))
    }

    /// docs/spec/sync/pages.yaml, Lean
    pub(crate) fn merges(changes: &[Value]) -> RemoteResult<Vec<PullMerge>> {
        let mut merges = Vec::new();
        for change in changes {
            let Some(Value::Array(merge)) = change.get("merge") else {
                continue;
            };
            let (Some(Value::String(table)), Some(Value::String(row))) =
                (change.get("table"), change.get("rowId"))
            else {
                return Err(RemoteError::protocol("a change names no table and row"));
            };
            let lineage = match change.get("lineage") {
                Some(Value::String(lineage)) => Some(lineage.as_str()),
                _ => None,
            };
            for manifest in merge {
                merges.push(PullMerge::decode(manifest.clone(), table, row, lineage)?);
            }
        }
        Ok(merges)
    }
}

/// docs/spec/sync/pages.yaml, Lean
///
/// # Errors
///
/// A change holding no fields, or a file named by other than its id.
pub fn hashes(
    changes: &[Value],
    files: Option<&Value>,
) -> RemoteResult<Vec<(String, Option<String>)>> {
    let mut held = BTreeMap::new();
    if let Some(Value::Array(files)) = files {
        for file in files {
            let Some(Value::String(id)) = file.get("storageId") else {
                return Err(RemoteError::protocol("a page file names no storage id"));
            };
            held.insert(
                id.as_str(),
                file.get("file")
                    .and_then(|file| file.get("sha256"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
        }
    }
    changes
        .iter()
        .map(|change| {
            let Some(Value::Object(fields)) = change.get("fields") else {
                return Err(RemoteError::protocol("a page change holds no fields"));
            };
            let body: ::value::Object = fields
                .iter()
                .filter(|(name, _)| *name != "_creationTime")
                .map(|(name, value)| (name, value.clone()))
                .collect();
            let mut plain = Hasher::new(Domain::PLAIN);
            plain.value(&Value::Object(body));
            let plain = Hex::encode(&plain.finish());
            let merge = change.get("merge").cloned();
            let named = match change.get("files") {
                Some(Value::Array(named)) => named
                    .iter()
                    .map(|id| match id {
                        Value::String(text) => Ok(Value::Array(vec![
                            id.clone(),
                            held.get(text.as_str()).cloned().unwrap_or(Value::Null),
                        ])),
                        _ => Err(RemoteError::protocol("a row's files must be strings")),
                    })
                    .collect::<RemoteResult<Vec<_>>>()?,
                _ => Vec::new(),
            };
            if merge.is_none() && named.is_empty() {
                return Ok((plain, None));
            }
            let mut member = Hasher::new(Domain::VALUE);
            member.value(&Value::Object(::value::Object::from([
                ("plainHash", Value::String(plain.clone())),
                ("merge", merge.unwrap_or_else(|| Value::Array(Vec::new()))),
                ("files", Value::Array(named)),
            ])));
            Ok((plain, Some(Hex::encode(&member.finish()))))
        })
        .collect()
}

/// One collaborative field as a page carries it (docs/spec/fields/feeds.yaml, Disclose): where it is,
/// and its `fieldRef`, which names it for its life and every record and entry of it; and what the
/// page discloses of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullMerge {
    pub table: String,
    pub id: String,
    pub field: String,
    pub reference: String,
    pub disclosed: Disclosed,
}

/// What a page discloses of a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Disclosed {
    /// A field the query did not read and that holds more than its empty value: the replica
    /// holds nothing of it.
    Lazy,
    /// A field at seq 0, its kind's empty value, on a deployment that holds no secret yet, so no
    /// field of it has started: the replica holds it empty, as it holds a field of a row it
    /// inserts, and follows it once a page discloses it under a capability.
    Unsealed,
    /// The seq the field's head stood at and the capability the page discloses, from which the
    /// replica follows its feed or opens its snapshot.
    Sealed(Capability),
}

/// What a page, a feed or a snapshot answer discloses of a field: the seq it names, and the
/// deployment's seal over the caller's identity, the field and that seq.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capability {
    pub seq: u64,
    pub cap: String,
}

/// The lineage pairs a feed answer or an opened snapshot names (docs/spec/storage/ids.md, Named):
/// each a hosted id and the id another replica minted for its row.
pub(crate) fn named(values: Vec<Value>) -> RemoteResult<Vec<storage::RemoteIdMapping>> {
    each(values, |pair| {
        let mut pair = Fields::exact(pair, "named row", &["table", "id", "lineage"])?;
        let named = storage::RemoteIdMapping {
            table: pair.string("table")?,
            server_document_id: pair.string("id")?,
            local_document_id: pair.string("lineage")?,
        };
        if value::Minted::decode(&named.local_document_id)
            .is_none_or(|minted| minted.table != named.table)
            || value::Hosted::decode(&named.server_document_id).is_none()
        {
            return Err(RemoteError::protocol(
                "a named row pairs no minted lineage with a hosted id",
            ));
        }
        Ok(named)
    })
}

impl Capability {
    pub(crate) fn decode(value: Value) -> RemoteResult<Self> {
        let mut fields = Fields::exact(value, "capability", &["seq", "cap"])?;
        Ok(Self {
            seq: fields.count("seq")?,
            cap: fields.string("cap")?,
        })
    }

    /// The seal as the store keeps it beside the field: its sixteen bytes.
    #[must_use]
    pub fn bytes(&self) -> Option<[u8; 16]> {
        value::Hex::array(&self.cap)
    }
}

impl PullMerge {
    /// docs/spec/sync/pages.yaml, Lean
    fn decode(value: Value, table: &str, id: &str, lineage: Option<&str>) -> RemoteResult<Self> {
        let mut wire = Fields::exact(value, "pull merge", &["field", "ref", "lazy", "seq", "cap"])?;
        let field = wire.string("field")?;
        let reference = match wire.optional_string("ref")? {
            Some(reference) => reference,
            None => storage::reference(table, lineage.unwrap_or(id), &field),
        };
        let lazy = wire.optional_boolean("lazy")?.unwrap_or(false);
        let seq = wire.optional_count("seq")?;
        let cap = wire.present_string("cap")?;
        let disclosed = match (lazy, seq, cap) {
            (true, None, None) => Disclosed::Lazy,
            (false, Some(0), None) => Disclosed::Unsealed,
            (false, Some(seq), Some(cap)) => Disclosed::Sealed(Capability { seq, cap }),
            _ => {
                return Err(RemoteError::protocol(
                    "embedded:pull merge field is neither lazy nor disclosed",
                ))
            }
        };
        Ok(Self {
            table: table.to_owned(),
            id: id.to_owned(),
            field,
            reference,
            disclosed,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullMember {
    pub table: String,
    pub id: String,
}

impl PullMember {
    /// Every member a wire array names.
    pub(crate) fn decode_all(value: Value) -> RemoteResult<Vec<Self>> {
        let Value::Array(items) = value else {
            return Err(RemoteError::protocol("page members must be an array"));
        };
        each(items, |value| {
            let mut fields = Fields::open(value, "page member")?;
            Ok(Self {
                table: fields.string("table")?,
                id: fields.string("rowId")?,
            })
        })
    }
}

/// The retained authored-result cache payload of a page: the normalized `result` skeleton
/// with each matched complete-document subtree encoded as `null` in place, plus the `resultRows`
/// addresses that splice those subtrees back at reconstruction.
#[derive(Debug, Clone, PartialEq)]
pub struct PullResult {
    pub skeleton: Value,
    pub rows: Vec<PullResultRow>,
    /// The collaborative values the skeleton names by reference, which the device reads from its
    /// own field store at the seq each names.
    pub fields: Vec<storage::ResultField>,
    /// The deployment's digest of the part (`resultHash`); none for a part the device stands in
    /// for a page the deployment has not answered.
    pub hash: Option<String>,
}

/// A page's part of its query's result as an answer carries it.
#[derive(Debug, Clone, PartialEq)]
pub enum PullPart {
    Whole(PullResult),
    /// A watch's answer that left the part the device last acknowledged as it is.
    Stands,
}

/// One `resultRows` address: an RFC 6901 JSON Pointer into the skeleton and the hosted row it
/// names, whole or projected onto `keys` (docs/spec/sync/pages.yaml, Projected). `row_id` stays
/// the hosted id verbatim; reconstruction resolves hosted to local.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullResultRow {
    pub path: String,
    pub table: String,
    pub row_id: String,
    pub keys: Vec<String>,
}

impl PullResultRow {
    /// docs/spec/sync/pages.yaml, Lean
    fn paged(members: &[PullMember], keys: &[String]) -> Vec<Self> {
        members
            .iter()
            .enumerate()
            .map(|(at, member)| Self {
                path: format!("/page/{at}"),
                table: member.table.clone(),
                row_id: member.id.clone(),
                keys: keys.to_vec(),
            })
            .collect()
    }

    /// Every address a wire array names.
    pub(crate) fn decode_all(value: Value) -> RemoteResult<Vec<Self>> {
        let Value::Array(items) = value else {
            return Err(RemoteError::protocol("result rows must be an array"));
        };
        each(items, |value| {
            let mut fields = Fields::open(value, "result row")?;
            Ok(Self {
                path: fields.string("path")?,
                table: fields.string("table")?,
                row_id: fields.string("rowId")?,
                keys: keys(fields.present("keys"))?,
            })
        })
    }
}

/// The keys a projected row holds, none for a row spliced whole.
fn keys(value: Option<Value>) -> RemoteResult<Vec<String>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let Value::Array(items) = value else {
        return Err(RemoteError::protocol("result row keys must be an array"));
    };
    each(items, |value| match value {
        Value::String(key) => Ok(key),
        _ => Err(RemoteError::protocol("a result row key must be a string")),
    })
}

/// Every collaborative value a wire array names by reference.
fn result_fields(value: Value) -> RemoteResult<Vec<storage::ResultField>> {
    let Value::Array(items) = value else {
        return Err(RemoteError::protocol("result fields must be an array"));
    };
    each(items, |value| {
        let mut fields = Fields::exact(
            value,
            "result field",
            &["path", "table", "rowId", "field", "seq", "at"],
        )?;
        Ok(storage::ResultField {
            path: fields.string("path")?,
            table: fields.string("table")?,
            row_id: fields.string("rowId")?,
            field: fields.string("field")?,
            seq: fields.count("seq")?,
            at: fields.string("at")?,
        })
    })
}

/// The rows a page's answer names as the page's members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullMembers {
    /// An open or a re-run reads the page whole: every row it holds.
    Whole(Vec<PullMember>),
    /// A watch's answer (docs/spec/sync/pages.yaml, Watch): these rows are members no longer.
    Changed { removed: Vec<PullMember> },
}

/// One complete authorized result from the app-defined retained pull query.
#[derive(Debug, Clone, PartialEq)]
pub struct PullPage {
    /// The page record's base (docs/spec/sync/pages.yaml, Base).
    pub base: i64,
    pub members: PullMembers,
    pub changes: Vec<PullChange>,
    /// The merge manifests of the rows `changes` carries, and of no other row.
    pub merge: Vec<PullMerge>,
    /// The files the rows `changes` carries name, as the deployment answered them where it ran
    /// the page.
    pub files: Vec<storage::RemoteFile>,
    pub result: Option<PullPart>,
    /// The deployment's snapshot these rows were read at, in server milliseconds: the transition
    /// or mutation response that carried them, never one the turn reached afterwards.
    pub read_at: Option<f64>,
    pub seam: Option<Value>,
}

impl PullPage {
    /// Whether the deployment is told what the store took up of this answer: a watch's answer
    /// that carried a body, dropped a row or carried its part.
    pub(crate) fn owed(&self) -> bool {
        match &self.members {
            PullMembers::Whole(_) => false,
            PullMembers::Changed { removed } => {
                !self.changes.is_empty()
                    || !removed.is_empty()
                    || matches!(self.result, Some(PullPart::Whole(_)))
            }
        }
    }

    /// The base the deployment holds the page at once the store holds this answer and the `ack`
    /// it owes is answered: each `ack` moves it on by one from the base its answer was made
    /// against.
    pub(crate) fn acknowledged(&self) -> i64 {
        self.base.saturating_add(i64::from(self.owed()))
    }

    /// The page the result fields `fields` hold beside its `members`, none of them past a page's
    /// own; `None` for an open's or re-run's members its changes name, in order. Only a watch's
    /// answer (`members` changed) may leave its part standing (docs/spec/sync/pages.yaml, Lean).
    pub(crate) fn fields(mut fields: Fields, members: Option<PullMembers>) -> RemoteResult<Self> {
        let base = fields.integer("base")?;
        let seam = fields.optional("seam");
        fields.only(&[
            "changes",
            "files",
            "result",
            "resultRows",
            "resultKeys",
            "resultFields",
            "resultHash",
        ])?;
        let changes = fields.array("changes")?;
        let hashes = hashes(&changes, fields.peek("files"))?;
        let mut merge = Vec::new();
        let changes = changes
            .into_iter()
            .zip(hashes)
            .map(|(change, (plain, hash))| {
                let (change, manifests) = PullChange::decode(change, plain, hash)?;
                merge.extend(manifests);
                Ok(change)
            })
            .collect::<RemoteResult<Vec<_>>>()?;
        let members = members.unwrap_or_else(|| {
            PullMembers::Whole(
                changes
                    .iter()
                    .map(|change| PullMember {
                        table: change.row.table.clone(),
                        id: change.row.id.clone(),
                    })
                    .collect(),
            )
        });
        let files = each(fields.array("files")?, PullFile::decode)?;
        let result = match fields.present("result") {
            Some(skeleton) => PullPart::Whole(PullResult {
                skeleton,
                rows: match (fields.present("resultRows"), &members) {
                    (Some(rows), _) => PullResultRow::decode_all(rows)?,
                    (None, PullMembers::Whole(members)) => {
                        PullResultRow::paged(members, &keys(fields.present("resultKeys"))?)
                    }
                    (None, PullMembers::Changed { .. }) => {
                        return Err(RemoteError::protocol(
                            "a watch's result part names no result rows",
                        ))
                    }
                },
                fields: result_fields(fields.required("resultFields")?)?,
                hash: Some(fields.string("resultHash")?),
            }),
            None if matches!(members, PullMembers::Changed { .. }) => PullPart::Stands,
            None => {
                return Err(RemoteError::protocol(
                    "an open's or re-run's page carries no result",
                ))
            }
        };
        Ok(Self {
            base,
            members,
            changes,
            merge,
            files,
            result: Some(result),
            read_at: None,
            seam,
        })
    }
}

/// A file a row a page's answer carries names: its hosted id, which the wire refuses unless it is
/// one, and what the deployment holds of it, `null` once it holds no such file.
struct PullFile;

impl PullFile {
    fn decode(value: Value) -> RemoteResult<storage::RemoteFile> {
        let mut fields = Fields::exact(value, "page file", &["storageId", "file"])?;
        let storage_id = fields.string("storageId")?;
        if value::Hosted::decode(&storage_id).is_none() {
            return Err(fields.invalid("storageId", "a deployment storage id"));
        }
        let file = match fields.required("file")? {
            Value::Null => storage::RemoteFileState::Gone,
            file => {
                let mut file = Fields::exact(
                    file,
                    "hosted file",
                    &["sha256", "size", "contentType", "creationTime", "url"],
                )?;
                storage::RemoteFileState::Hosted(storage::HostedFile {
                    sha256: file.string("sha256")?,
                    size: Self::count(&mut file, "size")?,
                    content_type: file.present_string("contentType")?,
                    created_time: Self::count(&mut file, "creationTime")?,
                    url: file.string("url")?,
                })
            }
        };
        Ok(storage::RemoteFile { storage_id, file })
    }

    fn count(fields: &mut Fields, name: &str) -> RemoteResult<i64> {
        let count = fields.count(name)?;
        i64::try_from(count).map_err(|_| fields.invalid(name, "a count within i64"))
    }
}

/// Every item of a wire array, each decoded by `decode`.
fn each<T>(
    items: Vec<Value>,
    decode: impl FnMut(Value) -> RemoteResult<T>,
) -> RemoteResult<Vec<T>> {
    items.into_iter().map(decode).collect()
}
