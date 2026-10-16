import type { DeploymentMetadata, UserIdentity } from "convex/server";
import { jsonToConvex, type JSONValue, type Value as ConvexValue } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError, storageError } from "../lib/error";
import { ADMISSION_CODES } from "../lib/refusal";
import { Value as RuntimeValue } from "../runtime/value";
import type { StoreSetupCandidate } from "./setup";
import type * as Call from "./call";
import type {
  Bound,
  ColValue,
  CommitOptions,
  CommitResult,
  CountSpec,
  DocAnswer,
  DocPage,
  DocRead,
  DocWrite,
  IdMapping,
  MergeFieldDef,
  PlanRead,
  PlanSpec,
  ReadSpec,
  RemoteMutationSettlement,
  RemoteScope,
  RemoteSubscription,
  RemoteTick,
  SearchSpec,
  StorageRowChange,
  StoreSchema,
  StoredDoc,
  WriteBatch,
} from "./types";
import type { Shapes } from "./shapes";
import { PENDING_COMMIT_TS, pendingColumn } from "./types";

/*
 * What crosses to an artifact as the call table declares it (`./call`), and what comes back. An
 * index value crosses tagged so a bigint and a double stay distinct; a document crosses as its
 * JSON, since its values carry markers only the runtime's codec revives; a batch crosses with its
 * pending commit timestamp flagged so the artifact allocates one.
 */

const I64_MIN = -(1n << 63n);
const I64_MAX = (1n << 63n) - 1n;

function checkedI64(value: bigint): bigint {
  if (value < I64_MIN || value > I64_MAX)
    throw new EmbeddedInvalidArgumentError(`bigint out of i64 range: ${value}`);
  return value;
}

const REJECTED = ["EMBEDDED_REJECTED", "EMBEDDED_REPLAY_RECLAIMED"] as const;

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
/** The Convex user identity a store or deployment holds, `null` for none. */
export function decodeIdentity(value: ConvexValue | undefined): UserIdentity | null {
  if (value === undefined || value === null) return null;
  const fields = RuntimeValue.convexJson(value);
  if (fields === null || typeof fields !== "object" || Array.isArray(fields))
    throw new EmbeddedInvariantError("a stored identity is not an object");
  const { tokenIdentifier, subject, issuer } = fields;
  if (
    typeof tokenIdentifier !== "string" ||
    typeof subject !== "string" ||
    typeof issuer !== "string"
  )
    throw new EmbeddedInvariantError("a stored identity names no token, subject or issuer");
  return { ...fields, tokenIdentifier, subject, issuer };
}

/** The deployment's metadata the store learned, or `undefined` before it has. */
export function decodeDeployment(value: ConvexValue | undefined): DeploymentMetadata | undefined {
  if (value === undefined) return undefined;
  const fields = RuntimeValue.convexJson(value);
  if (fields === null || typeof fields !== "object" || Array.isArray(fields))
    throw new EmbeddedInvariantError("a stored deployment's metadata is not an object");
  const { name, region } = fields;
  const deploymentClass = fields["class"];
  if (
    typeof name !== "string" ||
    (region !== null && typeof region !== "string") ||
    (deploymentClass !== "s16" &&
      deploymentClass !== "s256" &&
      deploymentClass !== "d1024" &&
      deploymentClass !== "d2048")
  )
    throw new EmbeddedInvariantError(
      "a stored deployment's metadata names no name, region or class",
    );
  return { name, region, class: deploymentClass };
}

/** A stored document, or `undefined` for none: a document is never `null`, so `null` is none. */
export function decodeDoc(value: ConvexValue | undefined): StoredDoc | undefined {
  return value === undefined || value === null ? undefined : storedDoc(value);
}

/** A point read's document, decoded from the row its table stores; `undefined` for none. */
export function decodeRow(rows: Shapes, row: Call.Row | null | undefined): StoredDoc | undefined {
  return row === undefined || row === null
    ? undefined
    : rows.decode(row.shape, row.records).docs[0];
}

/**
 * The documents a read of `ids` answered, one for each id in its order: the page holds the rows
 * found in that order, so a row stands at its id and an id it skips holds none.
 */
export function decodeRows(
  rows: Shapes,
  page: Call.Page,
  ids: readonly string[],
): (StoredDoc | undefined)[] {
  const { docs } = rows.decode(page.shape, page.records);
  let at = 0;
  return ids.map((id) => {
    const doc = docs[at];
    if (doc?._id !== id) return undefined;
    at += 1;
    return doc;
  });
}

// The writer stages only data `data()` checked as a Convex object, marking a pending commit
// timestamp in it, so a staged write's data is one and is not walked again to commit it.
function staged(write: DocWrite): Call.DocWrite;
function staged(write: DocWrite): unknown {
  return write;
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
export function decodePage(shapes: Shapes, page: Call.Page): DocPage {
  const rows = shapes.decode(page.shape, page.records);
  const sidecars = {
    next: page.next?.map((value) => column(value)) ?? null,
    versions: page.versions,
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
  if (spec.resumeAfterKey !== undefined)
    encoded.resumeAfterKey = spec.resumeAfterKey.map((value) => scalar(value));
  if (spec.merge !== undefined) encoded.merge = [...spec.merge];
  return encoded;
}

/** The largest count the call table carries, which stands for no bound. */
const U32_MAX = 0xffff_ffff;

function count(value: number): number {
  return Math.min(Math.max(0, Math.floor(value)), U32_MAX);
}

/**
 * A plan's bounds: unlike a page read's, an end bounded against `undefined` crosses as one, so the
 * store walks the range exactly.
 */
function planBounds(value: Bound[] | undefined): Call.Bound[] | undefined {
  return value?.map((bound): Call.Bound => {
    if (bound.kind === "eq") return { kind: "eq", value: scalar(bound.value) };
    const range: Call.Bound = { kind: "range" };
    if (bound.lowerInclusive !== undefined) {
      range.lower = scalar(bound.lower);
      if (bound.lowerInclusive) range.lowerInclusive = true;
    }
    if (bound.upperInclusive !== undefined) {
      range.upper = scalar(bound.upper);
      if (bound.upperInclusive) range.upperInclusive = true;
    }
    return range;
  });
}

const OPERATIONS: ReadonlySet<string> = new Set([
  "eq",
  "neq",
  "lt",
  "lte",
  "gt",
  "gte",
  "add",
  "sub",
  "mul",
  "div",
  "mod",
  "neg",
  "not",
  "and",
  "or",
]);

function malformed(): never {
  throw new EmbeddedInvalidArgumentError("invalid filter expression");
}

/** A serialized filter expression as the store evaluates it, each operand list as written. */
export function encodeFilter(json: JSONValue): Call.FilterExpr {
  const fields = typeof json === "object" && json !== null && !Array.isArray(json) ? json : {};
  const [entry, ...rest] = Object.entries(fields);
  if (entry === undefined || rest.length > 0) malformed();
  const [key, operand] = entry;
  const op = key.slice(1);
  if (key === "$field") {
    if (typeof operand !== "string") malformed();
    return { kind: "field", path: operand };
  }
  if (key === "$literal") {
    const undefinedLiteral =
      typeof operand === "object" &&
      operand !== null &&
      !Array.isArray(operand) &&
      Object.keys(operand).length === 1 &&
      "$undefined" in operand;
    return undefinedLiteral
      ? { kind: "literal" }
      : { kind: "literal", value: jsonToConvex(operand as JSONValue) };
  }
  if (!OPERATIONS.has(op) || operand === undefined) malformed();
  // `$neg` and `$not` take one operand; the rest a list.
  const args = op === "neg" || op === "not" ? [operand] : operand;
  if (!Array.isArray(args)) malformed();
  return { kind: "apply", op: op as Call.FilterOp, args: args.map(encodeFilter) };
}

export function encodePlanSpec(spec: PlanSpec): Call.PlanSpec {
  const encoded: Call.PlanSpec = {
    table: spec.table,
    order: spec.order,
    filters: spec.filters.map(encodeFilter),
    declared: [...spec.declared],
    staged: spec.staged.map(({ doc: { _id, _creationTime, ...fields }, key }) => ({
      id: _id,
      creationTime: _creationTime,
      fields: encodeDocData(fields),
      key: key.map((value) => scalar(value)),
    })),
    shadowed: [...spec.shadowed],
    take: count(spec.take),
    budgetRows: count(spec.budget.rows),
    budgetBytes: count(spec.budget.bytes),
    hosted: count(spec.hosted),
  };
  if (spec.index !== undefined) encoded.index = spec.index;
  const bounds = planBounds(spec.bounds);
  if (bounds !== undefined) encoded.bounds = bounds;
  if (spec.after !== undefined) encoded.after = spec.after.map((value) => scalar(value));
  if (spec.merge !== undefined) encoded.merge = [...spec.merge];
  if (spec.page !== undefined) {
    const { rows, bytes, pinned } = spec.page;
    encoded.page = {
      ...(rows === undefined ? {} : { rows: count(rows) }),
      ...(bytes === undefined ? {} : { bytes: count(bytes) }),
      ...(pinned ? { pinned } : {}),
    };
  }
  if (spec.end !== undefined) encoded.end = spec.end.map((value) => scalar(value));
  return encoded;
}

function column(value: Call.Scalar): ColValue {
  switch (value.kind) {
    case "null":
      return null;
    case "undefined":
      return undefined;
    case "commitTs":
      return PENDING_COMMIT_TS;
    default:
      return value.value;
  }
}

export function decodePlan(shapes: Shapes, read: Call.PlanPage): PlanRead {
  const key = (values: Call.Scalar[] | undefined) => values?.map(column);
  return {
    docs: decodePage(shapes, read.page).docs,
    order: read.order,
    staged: read.staged,
    read: read.read,
    bytes: read.bytes,
    scanned: read.scanned,
    after: key(read.after),
    exhausted: read.exhausted,
    cut: read.cut,
    last: key(read.last),
    middle: key(read.middle),
    disclosed: read.disclosed,
  };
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
  // The store looks staged rows up by id, so both lists travel in id order (ids are ASCII, so
  // code-unit order is byte order).
  const overlay: Record<string, unknown> = {
    staged: spec.staged
      .map(({ _id, _creationTime, ...fields }) => ({
        id: _id,
        creationTime: _creationTime,
        fields,
      }))
      .sort((left, right) => (left.id < right.id ? -1 : left.id > right.id ? 1 : 0)),
    deleted: [...spec.deleted].sort(),
    filters: spec.filters.map(({ field }) => field),
    filterValues: values,
  };
  if (spec.after !== undefined) overlay.after = { ...spec.after };
  return {
    table: spec.table,
    index: spec.index,
    query: spec.query,
    overlay: encodeDocData(overlay),
  };
}

/** The batch as the artifact commits it, and whether any of it awaits the commit timestamp. */
export function encodeBatch(batch: WriteBatch): {
  shape: Call.WriteBatch;
  pendingCommitTs: boolean;
} {
  let pending = batch.pendingCommitTs === true;
  // A collaborative field a mutation writes travels as its field write; the store keeps none in
  // a row.
  const written = new Map<string, Map<string, string[]>>();
  for (const write of batch.fieldWrites ?? []) {
    let rows = written.get(write.table);
    if (rows === undefined) written.set(write.table, (rows = new Map()));
    const fields = rows.get(write.id);
    if (fields === undefined) rows.set(write.id, [write.field]);
    else fields.push(write.field);
  }
  const shape: Call.WriteBatch = {
    docWrites: batch.docWrites.map((write) => {
      pending ||= write.pendingCommitTs === true;
      const fields = written.get(write.table)?.get(write.id);
      return staged(fields === undefined ? write : { ...write, data: without(write.data, fields) });
    }),
    deletes: batch.deletes,
    fieldWrites: batch.fieldWrites ?? [],
    freshIds: batch.freshIds ?? [],
    dataOnlyIds: batch.dataOnlyIds ?? [],
    idMappings: (batch.idMappings ?? []).map((entry) => encodeMapping(entry)),
    schedules: batch.schedules ?? [],
    cancels: batch.cancels ?? [],
    fileDeletes: batch.fileDeletes ?? [],
    ...(batch.completes === undefined ? {} : { completes: batch.completes }),
  };
  return { shape, pendingCommitTs: pending };
}

/** `data` without the top-level `fields`, copied only when it holds one. */
function without(
  data: Record<string, unknown>,
  fields: readonly string[],
): Record<string, unknown> {
  if (!fields.some((field) => Object.hasOwn(data, field))) return data;
  const kept: Record<string, unknown> = {};
  for (const key of Object.keys(data))
    if (!fields.includes(key)) RuntimeValue.put(kept, key, data[key]);
  return kept;
}

/** The mutation metadata a local or device commit carries, as the table declares it. */
function mutationOptions(options?: CommitOptions): {
  mutationArgs?: ConvexValue;
  mutationId?: string;
  mutationName?: string;
  mutationResult?: ConvexValue;
} {
  if (!options || options.source === "remote") return {};
  if (options.mutation === "push") return { mutationId: options.mutationId };
  if (options.mutation !== "terminal") return {};
  return {
    mutationArgs: options.mutationArgs,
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
  if (options.gate === true) encoded.gate = true;
  if (push !== undefined) {
    encoded.pushEnvelope = push.record;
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

function encodeField(field: MergeFieldDef): Call.MergeFieldDef {
  const optional = field.optional === true ? { optional: true } : {};
  switch (field.kind) {
    case "text":
      return {
        kind: "text",
        field: field.field,
        ...optional,
        ...(field.marks === true ? { shape: { kind: "text", marks: true } } : {}),
      };
    case "count":
      return { kind: field.kind, field: field.field, ...optional };
    case "doc":
      return {
        kind: "doc",
        field: field.field,
        projection: field.projection,
        ...optional,
        ...(field.shape === undefined ? {} : { shape: RuntimeValue.check(field.shape) }),
      };
    case "set":
      return { kind: "set", field: field.field, member: field.member, ...optional };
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
      if (table.document !== undefined) encodedTable.document = table.document;
      return encodedTable;
    }),
  };
  return encoded;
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
    deletedGenerations: candidate.deletedGenerations,
  };
}

function settlement(value: Call.Settlement): RemoteMutationSettlement {
  const { mutationId, functionName, retainedRevisions, hostedMs, rows, cause } = value;
  const base = { mutationId, functionName, retainedRevisions, hostedMs, rows };
  const caused = cause === undefined ? base : { ...base, cause };
  if (value.outcome === "applied") return { ...base, outcome: "applied" };
  const refusal = ADMISSION_CODES.find((code) => code === value.refusal);
  if (value.code === "EMBEDDED_INADMISSIBLE" && refusal !== undefined)
    return { ...caused, outcome: "rejected", code: value.code, refusal };
  const code = REJECTED.find((known) => known === value.code);
  if (code === undefined)
    throw new EmbeddedInvariantError(`storage settlement has an unknown code ${value.code}`);
  return { ...caused, outcome: "rejected", code };
}

/** The subscriptions a scope moves, each query's arguments, boundary and end as the values their Convex JSON spells. */
export function encodeScope(scope: RemoteScope): Call.Scope {
  const subscription = (held: RemoteSubscription): Call.Subscription => ({
    fn: held.fn,
    args: RuntimeValue.convex(held.args),
    resultCacheKey: held.resultCacheKey,
    ...(held.cursor === undefined
      ? {}
      : {
          cursor: {
            path: held.cursor.path,
            boundary: RuntimeValue.convex(held.cursor.boundary),
          },
        }),
    ...(held.end === undefined ? {} : { end: RuntimeValue.convex(held.end) }),
  });
  return { hold: scope.hold.map(subscription), release: scope.release.map(subscription) };
}

export function decodeTick(tick: Call.Tick): RemoteTick {
  const { events, ...rest } = tick;
  return {
    ...rest,
    events: events.map((event) =>
      event.kind === "settlement"
        ? { kind: "settlement", settlement: settlement(event.settlement) }
        : event,
    ),
  };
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

export function decodeDocAnswers(
  rows: Shapes,
  answers: readonly Call.DocReadAnswer[],
): DocAnswer[] {
  return answers.map((answer): DocAnswer => {
    switch (answer.kind) {
      case "doc":
        return { kind: "doc", doc: decodeRow(rows, answer.doc) };
      case "page":
        return { kind: "page", page: decodePage(rows, answer.page) };
      case "version":
        return { kind: "version", version: answer.version };
      case "error":
        return { kind: "error", error: storageError(answer.error) };
    }
  });
}
