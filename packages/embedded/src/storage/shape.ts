import type { Value as ConvexValue } from "convex/values";

import { base64, unbase64 } from "../lib/base64";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError, storageError } from "../lib/error";
import { record } from "../lib/record";
import { ADMISSION_CODES } from "../merge/refusal";
import { Value as RuntimeValue } from "../runtime/value";
import type { StoreSetupCandidate } from "./setup";
import type * as Call from "./call";
import type {
  Bound,
  ColValue,
  ColValues,
  CommitOptions,
  CommitResult,
  CountSpec,
  DocAnswer,
  DocPage,
  DocRead,
  IdMapping,
  MergeFieldDef,
  MergeOp,
  MergeRestore,
  MergeRevisionSnapshot,
  ReadSpec,
  RemoteMutationSettlement,
  RemoteTick,
  SearchPage,
  SearchSpec,
  StorageRowChange,
  StoreSchema,
  StoredDoc,
  TableDef,
  WriteBatch,
} from "./types";
import { Rows } from "./rows";
import { pendingColumn } from "./types";

/*
 * What crosses to an artifact as the call table declares it (`./call`), and what comes back. An
 * index value crosses tagged so a bigint and a double stay distinct; a document crosses as its
 * JSON, since its values carry markers only the runtime's codec revives; a batch crosses with its
 * pending commit timestamp flagged so the artifact allocates one.
 */

function checkedI64(value: bigint): bigint {
  const min = -(1n << 63n);
  const max = (1n << 63n) - 1n;
  if (value < min || value > max)
    throw new EmbeddedInvalidArgumentError(`bigint out of i64 range: ${value}`);
  return value;
}

const I64_MAX = (1n << 63n) - 1n;
const REJECTED = ["EMBEDDED_REJECTED", "EMBEDDED_DIVERGENCE", "EMBEDDED_REPLAY_RECLAIMED"] as const;

function scalar(value: ColValue, allowPending = false): Call.Scalar {
  if (pendingColumn(value)) {
    return allowPending ? { kind: "commitTs" } : { kind: "int", value: I64_MAX };
  }
  if (value === undefined) return { kind: "undefined" };
  if (value === null) return { kind: "null" };
  if (typeof value === "string") return { kind: "text", value };
  if (typeof value === "boolean") return { kind: "bool", value };
  if (typeof value === "bigint") return { kind: "int", value: checkedI64(value) };
  if (typeof value === "number") return { kind: "real", value };
  throw new EmbeddedInvalidArgumentError(`unsupported index value: ${typeof value}`);
}

function bounds(
  tableName: string,
  indexName: string | undefined,
  value: Bound[] | undefined,
): Call.Bound[] | undefined {
  if (!value) return undefined;
  if (!indexName) throw new EmbeddedInvariantError(`missing index for bounds on ${tableName}`);
  return value.map((bound): Call.Bound => {
    if (bound.kind === "eq") return { kind: "eq", value: scalar(bound.value) };
    const range: Call.Bound = { kind: "range" };
    if (bound.lower !== undefined) range.lower = scalar(bound.lower);
    if (bound.lowerInclusive) range.lowerInclusive = true;
    if (bound.upper !== undefined) range.upper = scalar(bound.upper);
    if (bound.upperInclusive) range.upperInclusive = true;
    return range;
  });
}

/** A document as the artifact holds it: JSON text whose values the runtime codec revives. */
/**
 * A stored document as the artifact answers it: decoded in one pass, its values already Convex
 * values, and settled, since the artifact refuses to answer a stored placeholder.
 */
function storedDoc(value: ConvexValue): StoredDoc {
  const doc = fieldsOf(value, "document");
  const { _id, _creationTime } = doc;
  if (typeof _id !== "string" || typeof _creationTime !== "number")
    throw new EmbeddedInvariantError("storage document has no id or creation time");
  return { ...doc, _id, _creationTime };
}

function fieldsOf(value: ConvexValue, what: string): Record<string, unknown> {
  const fields = RuntimeValue.plain(value);
  if (fields === undefined) throw new EmbeddedInvariantError(`storage ${what} is not an object`);
  return fields;
}

/** JSON the artifact wrote from its own typed value; the binding contract pins its shape. */
export function decodeJson<T>(text: string): T {
  return JSON.parse(text);
}

export function decodeJsonValue(text: string | null): unknown {
  return text === null ? undefined : RuntimeValue.decode(text);
}

/** A stored document, or `undefined` for none: a document is never `null`, so `null` is none. */
export function decodeDoc(value: ConvexValue | undefined): StoredDoc | undefined {
  return value === undefined || value === null ? undefined : storedDoc(value);
}

/** A point read's document, decoded from the row its table stores; `undefined` for none. */
export function decodeRow(row: Call.Row | null | undefined): StoredDoc | undefined {
  return row === undefined || row === null ? undefined : Rows.decode(row.shape, row.row).docs[0];
}

export function decodeDocFields(value: ConvexValue): Record<string, unknown> {
  return fieldsOf(value, "persisted device fields");
}

/** Document data checked as a Convex object; the artifact bounds its size. */
export function encodeDocData(data: unknown): ConvexValue {
  if (RuntimeValue.plain(data) === undefined) {
    throw new EmbeddedInvariantError("stored document data must be an object");
  }
  return RuntimeValue.check(data);
}

/**
 * A page as its rows decode: every document frozen, and the page with them, costed so the read
 * cache holds it without walking it again.
 */
export function decodePage(page: Call.Page): DocPage {
  const rows = Rows.decode(page.shape, page.rows);
  const local = page.localFields;
  const sidecars = {
    cursor: page.cursor ?? null,
    versions: page.versions,
    ...(local === undefined
      ? {}
      : {
          deviceFields: Object.fromEntries(
            Object.entries(local).map(([id, row]) => [
              id,
              fieldsOf(row, "persisted device fields"),
            ]),
          ),
        }),
  };
  const held = RuntimeValue.freeze({ ...sidecars, docs: [] }).bytes;
  return Object.freeze({
    ...sidecars,
    docs: rows.docs,
    ...(rows.cost === undefined ? {} : { cost: held + rows.cost }),
  });
}

export function encodeSpec(spec: ReadSpec): Call.ReadSpec {
  const encoded: Call.ReadSpec = { table: spec.table, order: spec.order };
  if (spec.index !== undefined) encoded.index = spec.index;
  const specBounds = bounds(spec.table, spec.index, spec.bounds);
  if (specBounds !== undefined) encoded.bounds = specBounds;
  if (spec.pageSize !== undefined) encoded.pageSize = spec.pageSize;
  if (spec.cursor !== undefined) encoded.cursor = spec.cursor;
  if (spec.resumeAfterKey !== undefined)
    encoded.resumeAfterKey = spec.resumeAfterKey.map((value) => scalar(value));
  if (spec.merge !== undefined) encoded.merge = [...spec.merge];
  return encoded;
}

export function encodeCountSpec(spec: CountSpec): Call.CountSpec {
  const encoded: Call.CountSpec = { table: spec.table };
  if (spec.index !== undefined) encoded.index = spec.index;
  const specBounds = bounds(spec.table, spec.index, spec.bounds);
  if (specBounds !== undefined) encoded.bounds = specBounds;
  return encoded;
}

export function encodeSearchSpec(spec: SearchSpec): Call.SearchSpec {
  // Keyed by position, so two filters on one field keep both values; an absent key is `undefined`.
  const values: Record<string, unknown> = {};
  for (const [at, { value }] of spec.filters.entries()) {
    if (value !== undefined && !pendingColumn(value)) values[`f${at}`] = value;
  }
  const encoded: Call.SearchSpec = {
    table: spec.table,
    index: spec.index,
    query: spec.query,
    filterFields: spec.filters.map(({ field }) => field),
    filterValues: encodeDocData(values),
    limit: spec.limit,
    // The store looks staged rows up by id, so both lists travel in id order (ids are ASCII, so
    // code-unit order is byte order).
    staged: spec.staged
      .map(({ _id, _creationTime, ...fields }) => ({
        id: _id,
        creationTime: _creationTime,
        fields: encodeDocData(fields),
      }))
      .sort((left, right) => (left.id < right.id ? -1 : left.id > right.id ? 1 : 0)),
    deleted: [...spec.deleted].sort(),
  };
  if (spec.after !== undefined) encoded.after = { ...spec.after };
  if (spec.merge !== undefined) encoded.merge = [...spec.merge];
  return encoded;
}

export function decodeSearchPage(page: Call.SearchPage): SearchPage {
  return {
    page: decodePage(page.page),
    ids: page.ids,
    scores: page.scores,
    more: page.more,
    capped: page.capped,
  };
}

export function encodeColumns(cols: ColValues, pending?: () => void): Call.Column[] {
  const entries = Array.isArray(cols) ? cols : Object.entries(cols);
  return entries.map(([name, value]) => {
    if (pendingColumn(value)) pending?.();
    return { name, value: scalar(value, true) };
  });
}

export function encodeOp(op: MergeOp): Call.MergeOp {
  const { table, id, field, plan, group } = op;
  return { table, id, field, seed: RuntimeValue.encode(op.seed), plan, group };
}

function encodeRestore(restore: MergeRestore): Call.MergeRestore {
  const { table, id, field } = restore;
  if ("clear" in restore) return { kind: "clear", table, id, field, fieldKind: restore.kind };
  return {
    kind: "checkpoint",
    table,
    id,
    field,
    fieldKind: restore.kind,
    bytes: new Uint8Array(restore.bytes),
    hash: restore.hash,
  };
}

/** The batch as the artifact commits it, and whether any of it awaits the commit timestamp. */
export function encodeBatch(batch: WriteBatch): {
  shape: Call.WriteBatch;
  pendingCommitTs: boolean;
} {
  let pending = batch.pendingCommitTs === true;
  const shape: Call.WriteBatch = {
    docWrites: batch.docWrites.map((docWrite) => {
      let pendingCommitTs =
        docWrite.pendingCommitTs === true || RuntimeValue.pending(docWrite.data);
      const cols = encodeColumns(docWrite.cols, () => {
        pendingCommitTs = true;
      });
      if (pendingCommitTs) pending = true;
      const write: Call.DocWrite = {
        table: docWrite.table,
        id: docWrite.id,
        data: encodeDocData(docWrite.data),
        cols,
        creationTime: docWrite.creationTime,
      };
      if (pendingCommitTs) write.pendingCommitTs = true;
      return write;
    }),
    deletes: batch.deletes,
    localFieldWrites: (batch.localFieldWrites ?? []).map((write) => {
      const pendingCommitTs = write.pendingCommitTs === true || RuntimeValue.pending(write.value);
      if (pendingCommitTs) pending = true;
      const encoded: Call.LocalFieldWrite = {
        table: write.table,
        id: write.id,
        field: write.field,
        value: RuntimeValue.check(write.value),
      };
      if (pendingCommitTs) encoded.pendingCommitTs = true;
      return encoded;
    }),
    localFieldDeletes: batch.localFieldDeletes ?? [],
    mergeOps: (batch.mergeOps ?? []).map((entry) => encodeOp(entry)),
    mergeRestores: (batch.mergeRestores ?? []).map((restore) => encodeRestore(restore)),
    freshIds: batch.freshIds ?? [],
    dataOnlyIds: batch.dataOnlyIds ?? [],
    idMappings: (batch.idMappings ?? []).map((entry) => encodeMapping(entry)),
    schedules: batch.schedules ?? [],
  };
  return { shape, pendingCommitTs: pending };
}

/** The mutation metadata a local commit carries, as the table declares it. */
export function mutationOptions(options?: CommitOptions): {
  mutationArgs?: ConvexValue;
  mutationIsFresh?: boolean;
  mutationId?: string;
  mutationName?: string;
  mutationResult?: ConvexValue;
} {
  if (!options || options.source !== "local" || options.mutation === "none") return {};
  if (options.mutation === "push") return { mutationId: options.mutationId };
  if (options.mutation === "existing") {
    return { mutationId: options.mutationId, mutationResult: options.mutationResult };
  }
  return {
    mutationArgs: options.mutationArgs,
    mutationIsFresh: options.mutationIsFresh,
    mutationId: options.mutationId,
    mutationName: options.mutationName,
    mutationResult: options.mutationResult,
  };
}

export function encodeOptions(
  options?: CommitOptions,
  batchHasCommitTs = false,
): Call.CommitOptions {
  if (!options) return { includeChanges: true, ...(batchHasCommitTs ? { commitTs: true } : {}) };
  const push =
    options.source === "local" && (options.mutation === "terminal" || options.mutation === "push")
      ? options.push
      : undefined;
  const encoded: Call.CommitOptions = {
    ...mutationOptions(options),
    includeChanges: options.changes === "include",
    source: options.source,
  };
  if (options.commitTs === true || batchHasCommitTs) encoded.commitTs = true;
  if (options.mutationResultCommitTs === true) encoded.mutationResultCommitTs = true;
  if (push !== undefined) {
    encoded.pushEnvelope = push.json;
    encoded.pushEnvelopeNowMs = push.nowMs;
    if (push.afterImagesCommitTs === true) encoded.pushAfterImagesCommitTs = true;
  }
  return encoded;
}

export function decodeCommit(result: Call.CommitResult): CommitResult {
  return {
    changedTables: result.changedTables,
    changes: result.changes.map((change): StorageRowChange => {
      const { id, table } = change;
      if (change.op === "delete") return { id, op: "delete", table };
      if (change.row === undefined)
        throw new EmbeddedInvariantError(`storage row change for ${table}:${id} is missing row`);
      return { id, op: "write", row: fieldsOf(change.row, "row"), table };
    }),
    commitSeq: result.commitSeq,
    ...(result.commitTs === undefined ? {} : { commitTs: result.commitTs }),
    mergeOps: result.mergeOps.map(({ intent, ...op }) => ({ ...op, intentJson: intent })),
  };
}

export function encodeMapping(mapping: IdMapping): Call.IdMapping {
  const { mapping: state, ...rest } = mapping;
  return { ...rest, state };
}

export function decodeMapping(mapping: Call.IdMapping): IdMapping {
  const { state, convexId, ...rest } = mapping;
  if (state === "local") return { ...rest, mapping: "local" };
  if (state === "mapped" && convexId !== undefined) return { ...rest, mapping: "mapped", convexId };
  if (state === "deleted")
    return { ...rest, mapping: "deleted", ...(convexId === undefined ? {} : { convexId }) };
  throw new EmbeddedInvariantError(`storage id mapping ${state} carries no convex id`);
}

export function decodeMaterialization(values: Call.Materialization[]): MergeRevisionSnapshot[] {
  return values.map((value) => ({ ...value, bytes: Uint8Array.from(value.bytes).buffer }));
}

function encodeField(field: MergeFieldDef): Call.MergeFieldDef {
  const optional = field.optional === true ? { optional: true } : {};
  switch (field.kind) {
    case "text":
    case "count":
      return { kind: field.kind, field: field.field, ...optional };
    case "doc":
      return {
        kind: "doc",
        field: field.field,
        projection: JSON.stringify(field.projection),
        ...optional,
        ...(field.paged === true ? { paged: true } : {}),
      };
    case "set":
      return { kind: "set", field: field.field, member: JSON.stringify(field.member), ...optional };
  }
}

function decodeField(field: Call.MergeFieldDef): MergeFieldDef {
  const optional = field.optional === true ? { optional: true as const } : {};
  switch (field.kind) {
    case "text":
    case "count":
      return { kind: field.kind, field: field.field, ...optional };
    case "doc":
      return {
        kind: "doc",
        field: field.field,
        projection: decodeJson(field.projection),
        ...optional,
        ...(field.paged === true ? { paged: true as const } : {}),
      };
    case "set":
      return { kind: "set", field: field.field, member: decodeJson(field.member), ...optional };
  }
}

export function encodeSchema(schema: StoreSchema): Call.Schema {
  const encoded: Call.Schema = {
    hash: schema.hash,
    tables: schema.tables.map((table): Call.TableDef => {
      const encodedTable: Call.TableDef = {
        name: table.name,
        placement: table.placement,
        columns: table.columns,
        // Search indexes travel among the indexes, named apart by `searchIndexes`.
        indexes: [...table.indexes, ...(table.searchIndexes ?? [])],
      };
      if (table.searchIndexes !== undefined && table.searchIndexes.length > 0)
        encodedTable.searchIndexes = table.searchIndexes.map(({ name }) => name);
      if (table.mergeFields !== undefined)
        encodedTable.mergeFields = table.mergeFields.map((field) => encodeField(field));
      if (table.localFields !== undefined)
        encodedTable.localFields = table.localFields.map((field) =>
          field.validator === undefined
            ? { field: field.field }
            : { field: field.field, validator: JSON.stringify(field.validator) },
        );
      if (table.document !== undefined) encodedTable.document = JSON.stringify(table.document);
      return encodedTable;
    }),
  };
  if (schema.setupHash !== undefined) encoded.setupHash = schema.setupHash;
  return encoded;
}

export function decodeSchema(schema: Call.Schema): StoreSchema {
  return {
    hash: schema.hash,
    ...(schema.setupHash === undefined ? {} : { setupHash: schema.setupHash }),
    tables: schema.tables.map((table): TableDef => ({
      name: table.name,
      placement: table.placement,
      columns: table.columns,
      indexes: table.indexes.filter(({ name }) => table.searchIndexes?.includes(name) !== true),
      ...(table.searchIndexes === undefined
        ? {}
        : {
            searchIndexes: table.indexes.filter(({ name }) => table.searchIndexes?.includes(name)),
          }),
      ...(table.mergeFields === undefined
        ? {}
        : { mergeFields: table.mergeFields.map((field) => decodeField(field)) }),
      ...(table.localFields === undefined
        ? {}
        : {
            localFields: table.localFields.map((field) =>
              field.validator === undefined
                ? { field: field.field }
                : { field: field.field, validator: decodeJson(field.validator) },
            ),
          }),
      ...(table.document === undefined ? {} : { document: decodeJson(table.document) }),
    })),
  };
}

export function decodeCandidate(candidate: Call.MigrationCandidate): StoreSetupCandidate {
  return {
    activeGeneration: candidate.activeGeneration,
    generation: candidate.candidateGeneration,
    ...(candidate.cleanupGeneration === undefined
      ? {}
      : { cleanupGeneration: candidate.cleanupGeneration }),
    required: candidate.required,
    resumed: candidate.resumed,
    setupComplete: candidate.setupComplete,
    sourceSchema: decodeSchema(candidate.sourceSchema),
    deletedGenerations: candidate.deletedGenerations,
  };
}

function settlement(value: Call.Settlement): RemoteMutationSettlement {
  const { mutationId, functionName, retainedRevisions, hostedMs, cause } = value;
  const base = { mutationId, functionName, retainedRevisions, hostedMs };
  const caused = cause === undefined ? base : { ...base, cause };
  if (value.outcome === "applied") return { ...base, outcome: "applied" };
  if (value.outcome === "conflict")
    return { ...caused, outcome: "conflict", code: "EMBEDDED_CONFLICT" };
  const refusal = ADMISSION_CODES.find((code) => code === value.refusal);
  if (value.code === "EMBEDDED_INADMISSIBLE" && refusal !== undefined)
    return { ...caused, outcome: "rejected", code: value.code, refusal };
  const code = REJECTED.find((known) => known === value.code);
  if (code === undefined)
    throw new EmbeddedInvariantError(`storage settlement has an unknown code ${value.code}`);
  return { ...caused, outcome: "rejected", code };
}

export function decodeTick(tick: Call.Tick): RemoteTick {
  const { settlements, ...rest } = tick;
  return { ...rest, settlements: settlements.map((each) => settlement(each)) };
}

/** An origin page as the setup pass reads it: bytes as base64, one JSON text. */
export function encodeOriginPage(page: Call.OriginPage): string {
  const { cursor } = page;
  return JSON.stringify({
    records: page.records.map((entry) => ({
      identityKey: entry.identityKey,
      kind: entry.kind,
      recordKey: base64(entry.recordKey),
      flags: entry.flags,
      payload: base64(entry.payload),
      payloadHash: base64(entry.payloadHash),
    })),
    cursor:
      cursor === undefined
        ? null
        : {
            identityKey: cursor.identityKey,
            kind: cursor.kind,
            recordKey: base64(cursor.recordKey),
          },
  });
}

/** The origin cursor the setup pass carries as JSON text, as the table declares it. */
export function decodeOriginCursor(text: string): Call.OriginCursor {
  const { identityKey, kind, recordKey } = record(JSON.parse(text)) ?? {};
  if (typeof identityKey !== "string" || typeof kind !== "number" || typeof recordKey !== "string")
    throw new EmbeddedInvariantError("storage origin cursor is invalid");
  return { identityKey, kind, recordKey: unbase64(recordKey) };
}

export function encodeDocRead(read: DocRead): Call.DocReadRequest {
  switch (read.kind) {
    case "doc":
      return read.merge === undefined
        ? { kind: "doc", table: read.table, id: read.id }
        : { kind: "doc", table: read.table, id: read.id, merge: [...read.merge] };
    case "page":
      return { kind: "page", spec: encodeSpec(read.spec) };
    case "version":
      return { kind: "version", table: read.table, id: read.id };
  }
}

export function decodeDocAnswers(answers: readonly Call.DocReadAnswer[]): DocAnswer[] {
  return answers.map((answer): DocAnswer => {
    switch (answer.kind) {
      case "doc":
        return { kind: "doc", doc: decodeRow(answer.doc) };
      case "page":
        return { kind: "page", page: decodePage(answer.page) };
      case "version":
        return { kind: "version", version: answer.version };
      case "error":
        return { kind: "error", error: storageError(answer.error) };
    }
  });
}
