use std::{collections::BTreeMap, ffi::CString, path::Path, ptr};

use binding::{
    Column, ColumnDef, CommitOptions, DocWrite, Failure, IndexDef, Placement, Reader, Refusal,
    Reply, RowRef, Scalar, Schema, Source, StoreCall, TableDef, Value, WriteBatch, Writer,
};
use convex_embedded_mobile::{
    cem_buffer_free, cem_close, cem_delete_path, cem_open_path, cem_request,
};

/// One store behind the mobile C ABI, reached only by encoded calls.
pub(crate) struct Store(u64);

impl Store {
    pub(crate) fn open(path: &Path) -> Self {
        let path = CString::new(path.to_string_lossy().into_owned()).expect("a path without NUL");
        // SAFETY: `path` is a NUL-terminated string that outlives this synchronous call, the
        // optional keys are null (`None`), and a null error pointer drops the failure.
        let handle =
            unsafe { cem_open_path(path.as_ptr(), ptr::null(), ptr::null(), ptr::null_mut()) };
        assert_ne!(handle, 0, "the store should open");
        Self(handle)
    }

    /// Deletes the store at `path` through the bridge, answering its failure's text.
    pub(crate) fn delete(path: &Path) -> Result<(), String> {
        let path = CString::new(path.to_string_lossy().into_owned()).expect("a path without NUL");
        // SAFETY: `path` is a NUL-terminated string that outlives this synchronous call.
        let buffer = unsafe { cem_delete_path(path.as_ptr()) };
        let failure = if buffer.len == 0 {
            None
        } else {
            // SAFETY: a non-empty buffer from `cem_delete_path` owns `len` bytes at `ptr`.
            let bytes = unsafe { std::slice::from_raw_parts(buffer.ptr, buffer.len) };
            Some(String::from_utf8_lossy(bytes).into_owned())
        };
        // SAFETY: `buffer` was returned by `cem_delete_path` and is freed exactly once.
        unsafe { cem_buffer_free(buffer) };
        failure.map_or(Ok(()), Err)
    }

    /// The reply bytes the bridge gives `request`.
    pub(crate) fn invoke(&self, request: &[u8]) -> Vec<u8> {
        // SAFETY: `request` is a live slice of `len` bytes for this synchronous call.
        let buffer = unsafe { cem_request(self.0, request.as_ptr(), request.len()) };
        let reply = if buffer.len == 0 {
            Vec::new()
        } else {
            // SAFETY: a non-empty buffer from `cem_request` owns `len` initialized bytes at `ptr`.
            unsafe { std::slice::from_raw_parts(buffer.ptr, buffer.len) }.to_vec()
        };
        // SAFETY: `buffer` was returned by `cem_request` and is freed exactly once.
        unsafe { cem_buffer_free(buffer) };
        reply
    }

    pub(crate) fn call<T>(
        &self,
        call: &StoreCall,
        read: &mut dyn FnMut(&mut Reader<'_>) -> Result<T, Refusal>,
    ) -> Result<T, Failure> {
        let mut out = Writer::new();
        call.encode(&mut out);
        Reply::decode(&self.invoke(&out.finish()), read)
    }

    pub(crate) fn done(&self, call: &StoreCall) -> Result<(), Failure> {
        self.call(call, &mut |_| Ok(()))
    }

    pub(crate) fn close(self) {
        if let Err(failure) = self.closed() {
            panic!("the store should close: {failure}");
        }
    }

    /// Closes the store through the bridge, answering its failure's text.
    pub(crate) fn closed(self) -> Result<(), String> {
        let buffer = cem_close(self.0);
        let failure = if buffer.len == 0 {
            None
        } else {
            // SAFETY: a non-empty buffer from `cem_close` owns `len` bytes at `ptr`.
            let bytes = unsafe { std::slice::from_raw_parts(buffer.ptr, buffer.len) };
            Some(String::from_utf8_lossy(bytes).into_owned())
        };
        // SAFETY: `buffer` was returned by `cem_close` and is freed exactly once.
        unsafe { cem_buffer_free(buffer) };
        failure.map_or(Ok(()), Err)
    }
}

pub(crate) fn schema(hash: char, tables: Vec<TableDef>) -> Schema {
    Schema {
        hash: hash.to_string().repeat(64),
        tables,
    }
}

/// A replicated `issues` table with a `status` column and index.
pub(crate) fn issues() -> TableDef {
    TableDef {
        search_indexes: None,
        name: "issues".to_owned(),
        placement: Placement::Replicated,
        columns: vec![ColumnDef {
            name: "status".to_owned(),
            field: Some("status".to_owned()),
        }],
        merge_fields: None,
        document: None,
        indexes: vec![IndexDef {
            name: "by_status".to_owned(),
            fields: vec!["status".to_owned()],
            columns: Some(vec!["status".to_owned()]),
        }],
    }
}

pub(crate) fn batch() -> WriteBatch {
    WriteBatch {
        doc_writes: vec![],
        deletes: vec![],
        merge_ops: vec![],
        merge_seeds: vec![],
        fresh_ids: vec![],
        data_only_ids: vec![],
        id_mappings: vec![],
        schedules: vec![],
        completes: None,
        cancels: Vec::new(),
    }
}

/// A local commit of one fresh `issues` row whose document holds `status` and is indexed as `open`.
pub(crate) fn issue(id: &str, status: &str, creation_time: f64) -> StoreCall {
    StoreCall::Commit {
        batch: WriteBatch {
            doc_writes: vec![DocWrite {
                table: "issues".to_owned(),
                id: id.to_owned(),
                data: Value::Object(BTreeMap::from([(
                    "status".to_owned(),
                    Value::String(status.to_owned()),
                )])),
                cols: vec![Column {
                    name: "status".to_owned(),
                    value: Scalar::Text {
                        value: "open".to_owned(),
                    },
                }],
                creation_time,
                pending_commit_ts: false,
            }],
            fresh_ids: vec![RowRef {
                table: "issues".to_owned(),
                id: id.to_owned(),
            }],
            ..batch()
        },
        options: options(Source::Local),
    }
}

pub(crate) fn options(source: Source) -> CommitOptions {
    CommitOptions {
        commit_ts: false,
        include_changes: false,
        source: Some(source),
        mutation_id: None,
        mutation_name: None,
        mutation_args: None,
        mutation_result: None,
        mutation_is_fresh: false,
        mutation_result_commit_ts: false,
        push_envelope: None,
        push_envelope_now_ms: None,
        push_after_images_commit_ts: false,
    }
}
