import { Value as RuntimeValue } from "../runtime/value";
import type { UserIdentity } from "convex/server";
import type { JSONValue } from "convex/values";

import { record } from "../lib/record";
import type { CandidateStep, StoreSetupCandidate } from "./setup";
import type {
  ObjectFieldType,
  RecordKeyValidatorJSON,
  RecordValueValidatorJSON,
  ValidatorJSON,
} from "convex/values";
import type {
  Bound,
  ColumnDef,
  ColValue,
  ColValues,
  CommitMergeWireOp,
  CommitOptions,
  CommitResult,
  CountSpec,
  DirtyHeadDebug,
  DocPage,
  FileMetadata,
  FileStore,
  IdMapping,
  IndexDef,
  KeyPage,
  LocalFieldDef,
  MergeFieldDef,
  MergeAuthorExecution,
  MergeChangePage,
  MergeCheckpoint,
  MergeEffect,
  MergeEffectCursor,
  MergeEffectPage,
  MergeFieldKind,
  MergeManifest,
  MergeObservation,
  MergeOp,
  MergeRestore,
  MergeRevisionSnapshot,
  MergeToken,
  MergeVisibilityGroup,
  MergeWireIntent,
  MutationRecord,
  PendingUpload,
  ReadSpec,
  RemoteDocDebug,
  RemoteDocPushWire,
  RemoteIdentity,
  RemoteMutationSettlement,
  RemoteReroot,
  RemoteTick,
  ResultEntry,
  ScheduledFunctionKind,
  ScheduledJob,
  ScheduledState,
  StorageRowChange,
  StoredDoc,
  StoreSchema,
  TableDef,
  WriteBatch,
} from "./types";
import { pendingColumn } from "./types";

/*
 * The artifact shapes: what a native, WASM, or mobile store answers with and accepts. Every
 * artifact is generated from the same Rust types, so one decoder per shape serves every adapter.
 * Counts arrive as `bigint` or `number` by artifact; bytes arrive as `Uint8Array`; documents and
 * some payloads arrive as JSON text.
 */

export interface TaggedValue {
  text?: string;
  real?: number;
  int?: string;
  bool?: boolean;
  undef?: boolean;
  commitTs?: boolean;
}

export interface ColumnValue extends TaggedValue {
  name: string;
}

export interface BoundShape {
  kind: "eq" | "range";
  value?: TaggedValue;
  lower?: TaggedValue;
  lowerInclusive?: boolean;
  upper?: TaggedValue;
  upperInclusive?: boolean;
}

export interface ReadSpecShape {
  table: string;
  index?: string;
  bounds?: BoundShape[];
  order: "asc" | "desc";
  pageSize?: number;
  cursor?: string;
  resumeAfterKey?: TaggedValue[];
  merge?: readonly string[];
}

export interface CountSpecShape {
  table: string;
  index?: string;
  bounds?: BoundShape[];
}

export interface DocWriteShape {
  table: string;
  id: string;
  data: string;
  cols: ColumnValue[];
  creationTime: number;
  pendingCommitTs?: true;
}

export interface WriteBatchShape {
  docWrites: DocWriteShape[];
  deletes: { table: string; id: string }[];
  localFieldWrites?: {
    table: string;
    id: string;
    field: string;
    valueJson: string;
    pendingCommitTs?: true;
  }[];
  localFieldDeletes?: { table: string; id: string; field: string }[];
  mergeOps?: MergeOpShape[];
  mergeRestores?: MergeRestoreShape[];
  freshIds: { table: string; id: string }[];
  dataOnlyIds?: { table: string; id: string }[];
  idMappings: IdMappingShape[];
  schedules?: ScheduledJobShape[];
}

export type MergeRestoreShape =
  | {
      table: string;
      id: string;
      field: string;
      kind: MergeFieldKind;
      bytes: Uint8Array;
      hash: string;
    }
  | { table: string; id: string; field: string; kind: MergeFieldKind; clear: true };

export type MergeOpShape =
  | { table: string; id: string; field: string; seedJson: string; kind: "count.add"; delta: number }
  | {
      table: string;
      id: string;
      field: string;
      seedJson: string;
      kind: "field.merge";
      update: Uint8Array;
    }
  | {
      table: string;
      id: string;
      field: string;
      seedJson: string;
      kind: "set.add";
      valueJson: string;
    }
  | {
      table: string;
      id: string;
      field: string;
      seedJson: string;
      kind: "set.delete";
      valueJson: string;
    }
  | {
      table: string;
      id: string;
      field: string;
      seedJson: string;
      kind: "text.splice";
      index: number;
      delete: number;
      insert: string;
    };

export interface CommitOptionsShape {
  commitTs?: boolean;
  includeChanges?: boolean;
  mutationArgs?: string;
  mutationIsFresh?: boolean;
  mutationId?: string;
  mutationName?: string;
  mutationResult?: string;
  mutationResultCommitTs?: true;
  pushEnvelopeJson?: string;
  pushEnvelopeNowMs?: number;
  pushAfterImagesCommitTs?: true;
  source?: "local" | "remote" | "device";
}

export interface IdMappingShape {
  table: string;
  localId?: string;
  convexId?: string | null;
  state: "local" | "mapped" | "deleted";
  createdTime?: bigint | number;
  updatedTime?: bigint | number;
}

export interface FileMetadataShape {
  storageId?: string;
  sha256: string;
  size: bigint | number;
  contentType?: string | null;
  source?: string | null;
  createdTime?: bigint | number;
  updatedTime?: bigint | number;
}

export interface PendingUploadShape {
  localStorageId?: string;
  sha256: string;
  size: bigint | number;
  contentType?: string | null;
  state: "pending" | "claimed";
  owner?: string | null;
  leaseUntil?: bigint | number | null;
  createdTime?: bigint | number;
  updatedTime?: bigint | number;
}

export interface ScheduledJobShape {
  jobId?: string;
  kind: "mutation" | "action";
  name: string;
  args: string;
  dueTime?: bigint | number;
  state: ScheduledJob["state"];
  leaseUntil?: bigint | number | null;
  createdTime?: bigint | number;
  updatedTime?: bigint | number;
}

export type MergeEffectCursorShape = {
  createdTime: number | bigint;
  effectId: string;
  cursor: string;
};

const fields = (value: unknown, what: string): Record<string, unknown> => {
  const found = record(value);
  if (found === undefined) throw new Error(`storage ${what} is not an object`);
  return found;
};
const list = (value: unknown, what: string): unknown[] => {
  if (!Array.isArray(value)) throw new Error(`storage ${what} is not a list`);
  return value;
};
const text = (value: unknown, what: string): string => {
  if (typeof value !== "string") throw new Error(`storage ${what} is not text`);
  return value;
};
const flag = (value: unknown, what: string): boolean => {
  if (typeof value !== "boolean") throw new Error(`storage ${what} is not a flag`);
  return value;
};
const bytes = (value: unknown, what: string): Uint8Array => {
  if (!(value instanceof Uint8Array)) throw new Error(`storage ${what} is not bytes`);
  return value;
};
const absent = (value: unknown): value is null | undefined => value === null || value === undefined;
const optional = <T>(value: unknown, read: (value: unknown) => T): T | undefined =>
  absent(value) ? undefined : read(value);
const kind = (value: unknown, what: string): MergeFieldKind => {
  if (value !== "text" && value !== "count" && value !== "doc" && value !== "set") {
    throw new Error(`storage ${what} kind is invalid: ${String(value)}`);
  }
  return value;
};

/** A safe integer from the artifact's `bigint` or `number` count. */
export function count(value: unknown, what: string): number {
  if (value === undefined) throw new Error(`storage ${what} is missing`);
  if (typeof value === "bigint") {
    if (value > BigInt(Number.MAX_SAFE_INTEGER) || value < BigInt(Number.MIN_SAFE_INTEGER)) {
      throw new Error(`storage ${what} exceeds safe integer range: ${value}`);
    }
    return Number(value);
  }
  if (typeof value !== "number") throw new Error(`storage ${what} is not a number`);
  if (!Number.isSafeInteger(value))
    throw new Error(`storage ${what} is not a safe integer: ${value}`);
  return value;
}

function actorId(value: unknown, what: string): string {
  if (
    typeof value !== "string" ||
    !/^[0-9a-f]{32}$/.test(value) ||
    value === "00000000000000000000000000000000"
  ) {
    throw new Error(`storage ${what} must be a nonzero lowercase 32-hex string`);
  }
  return value;
}

function checkedI64(value: bigint): bigint {
  const min = -(1n << 63n);
  const max = (1n << 63n) - 1n;
  if (value < min || value > max) throw new Error(`bigint out of i64 range: ${value}`);
  return value;
}

function commitTs(value: string): bigint {
  try {
    return checkedI64(BigInt(value));
  } catch {
    throw new Error(`storage returned an invalid commit timestamp: ${value}`);
  }
}

const MAX_DOCUMENT_BYTES = 1024 * 1024;

function docData(data: Parameters<typeof RuntimeValue.encode>[0]): string {
  const encoded = RuntimeValue.encode(data);
  if (encoded.charCodeAt(0) !== 0x7b) {
    throw new Error(`stored document data must be a JSON object, got: ${encoded.slice(0, 32)}`);
  }
  if (encoded.length > MAX_DOCUMENT_BYTES) {
    throw new Error(
      `document exceeds the maximum size of ${MAX_DOCUMENT_BYTES} bytes (got ${encoded.length}).`,
    );
  }
  return encoded;
}

/** A JSON object payload the artifact wrote; JSON by construction, an object by check. */
function json(payload: unknown, what: string): { [key: string]: JSONValue } {
  const parsed: unknown = JSON.parse(text(payload, what));
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed))
    throw new Error(`storage ${what} is not an object`);
  return Object.fromEntries(Object.entries(parsed));
}

function userIdentity(value: unknown, what: string): UserIdentity | null {
  if (absent(value)) return null;
  const claims = fields(value, what);
  const { tokenIdentifier, subject, issuer } = claims;
  if (
    typeof tokenIdentifier !== "string" ||
    typeof subject !== "string" ||
    typeof issuer !== "string"
  )
    throw new Error(`storage ${what} lacks its identity claims`);
  return { ...claims, tokenIdentifier, subject, issuer };
}

function storedDoc(value: unknown): StoredDoc {
  const doc = fields(value, "document");
  const { _id, _creationTime } = doc;
  if (typeof _id !== "string" || typeof _creationTime !== "number")
    throw new Error("storage document has no id or creation time");
  RuntimeValue.revive(doc);
  RuntimeValue.settled(doc, "persisted storage document");
  return { ...doc, _id, _creationTime };
}

function deviceFields(value: unknown, what: string): Record<string, unknown> {
  const local = fields(value, what);
  RuntimeValue.revive(local);
  RuntimeValue.settled(local, what);
  return local;
}

/** A merge intent as the store recorded it; the op names which fields it must carry. */
function mergeIntent(value: unknown): MergeWireIntent {
  const intent = fields(value, "merge intent");
  const { op, seed } = intent;
  const seeded = seed === undefined ? {} : { seed };
  switch (op) {
    case "splice": {
      const { index, delete: deleted, insert } = intent;
      if (typeof index !== "number" || typeof deleted !== "number" || typeof insert !== "string")
        throw new Error("merge intent splice is malformed");
      return { op, index, delete: deleted, insert, ...seeded };
    }
    case "add":
      if (typeof intent.delta === "number") return { op, delta: intent.delta, ...seeded };
      if ("value" in intent) return { op, value: intent.value, ...seeded };
      throw new Error("merge intent add carries neither a delta nor a value");
    case "delete":
      if (!("value" in intent)) throw new Error("merge intent delete carries no value");
      return { op, value: intent.value, ...seeded };
    case "merge":
      return { op, updateHash: text(intent.updateHash, "merge intent update hash") };
    case "initialize":
      return { op, value: intent.value };
    default:
      throw new Error("merge wire intent is not a canonical operation object");
  }
}

function tagged(value: ColValue, allowPending = false): TaggedValue {
  if (pendingColumn(value)) {
    if (!allowPending) return { int: ((1n << 63n) - 1n).toString() };
    return { commitTs: true };
  }
  if (value === undefined) return { undef: true };
  if (value === null) return {};
  if (typeof value === "string") return { text: value };
  if (typeof value === "boolean") return { bool: value };
  if (typeof value === "bigint") return { int: checkedI64(value).toString() };
  if (typeof value === "number") return { real: value };
  throw new Error(`unsupported index value: ${typeof value}`);
}

function bounds(
  tableName: string,
  indexName: string | undefined,
  value: Bound[] | undefined,
): BoundShape[] | undefined {
  if (!value) return undefined;
  if (!indexName) throw new Error(`missing index for bounds on ${tableName}`);
  return value.map((bound) =>
    bound.kind === "eq"
      ? { kind: "eq", value: tagged(bound.value) }
      : {
          kind: "range",
          lower: bound.lower === undefined ? undefined : tagged(bound.lower),
          lowerInclusive: bound.lowerInclusive,
          upper: bound.upper === undefined ? undefined : tagged(bound.upper),
          upperInclusive: bound.upperInclusive,
        },
  );
}

function reroots(value: unknown, what: string): RemoteReroot[] {
  return list(value, what).map((entry) => {
    const reroot = fields(entry, what);
    return {
      table: text(reroot.table, what),
      id: text(reroot.id, what),
      revId: text(reroot.revId, what),
    };
  });
}

function settlement(value: unknown): RemoteMutationSettlement {
  const entry = fields(value, "settlement");
  const base = {
    mutationId: text(entry.mutationId, "settlement mutation"),
    functionName: text(entry.functionName, "settlement function"),
    retainedRevisions: reroots(entry.retainedRevisions, "settlement revisions"),
    ...(typeof entry.hostedMs === "number" ? { hostedMs: entry.hostedMs } : {}),
  };
  const cause = record(entry.cause);
  const caused =
    cause === undefined
      ? {}
      : {
          cause: {
            message: text(cause.message, "settlement cause"),
            ...(typeof cause.code === "string" ? { code: cause.code } : {}),
          },
        };
  switch (entry.outcome) {
    case "applied":
      return { ...base, outcome: "applied" };
    case "conflict":
      return { ...base, outcome: "conflict", code: "EMBEDDED_CONFLICT", ...caused };
    case "rejected":
      if (entry.code !== "EMBEDDED_REJECTED" && entry.code !== "EMBEDDED_DIVERGENCE")
        throw new Error("storage settlement rejection code is invalid");
      return { ...base, outcome: "rejected", code: entry.code, ...caused };
    default:
      throw new Error("storage settlement outcome is invalid");
  }
}

function effectCursor(value: unknown): MergeEffectCursor {
  const cursor = fields(value, "merge effect cursor");
  return {
    createdTime: count(cursor.createdTime, "merge effect cursor time"),
    effectId: text(cursor.effectId, "merge effect cursor id"),
    cursor: text(cursor.cursor, "merge effect cursor"),
  };
}

function token(value: unknown, what: string): MergeToken {
  const found = fields(value, what);
  return { bytes: Uint8Array.from(bytes(found.bytes, what)), key: text(found.key, what) };
}

export const Doc = {
  decode(payload: unknown): StoredDoc | undefined {
    return absent(payload) ? undefined : storedDoc(JSON.parse(text(payload, "document")));
  },
  data(data: Parameters<typeof RuntimeValue.encode>[0]): string {
    return docData(data);
  },
};

export const Page = {
  decode(input: unknown): DocPage {
    const page = fields(input, "page");
    const versions = record(page.versions);
    return {
      docs: list(JSON.parse(text(page.text, "page")), "documents").map(storedDoc),
      cursor: optional(page.cursor, (cursor) => text(cursor, "page cursor")) ?? null,
      ...(versions === undefined
        ? {}
        : {
            versions: Object.fromEntries(
              Object.entries(versions).map(([id, version]) => [id, count(version, "version")]),
            ),
          }),
      ...(typeof page.localFieldsJson === "string"
        ? {
            deviceFields: Object.fromEntries(
              Object.entries(fields(JSON.parse(page.localFieldsJson), "device fields")).map(
                ([id, row]) => [id, deviceFields(row, "persisted device fields")],
              ),
            ),
          }
        : {}),
    };
  },
};

export const Keys = {
  decode(input: unknown): KeyPage {
    const page = fields(input, "key page");
    const keys = fields(JSON.parse(text(page.text, "key page")), "key page");
    return {
      ids: list(keys.ids, "key page ids").map((id) => text(id, "key page id")),
      creationTimes: list(keys.cts, "key page times").map((time) =>
        typeof time === "number" ? time : count(time, "key page time"),
      ),
      cursor: optional(page.cursor, (cursor) => text(cursor, "key page cursor")) ?? null,
    };
  },
};

export const DeviceFields = {
  decode(payload: unknown): Record<string, unknown> {
    return deviceFields(JSON.parse(text(payload, "device fields")), "persisted device fields");
  },
};

export const Spec = {
  encode(spec: ReadSpec): ReadSpecShape {
    return {
      table: spec.table,
      index: spec.index,
      bounds: bounds(spec.table, spec.index, spec.bounds),
      order: spec.order,
      pageSize: spec.pageSize,
      cursor: spec.cursor,
      resumeAfterKey: spec.resumeAfterKey?.map((value) => tagged(value)),
      merge: spec.merge ? [...spec.merge] : undefined,
    };
  },
  count(spec: CountSpec): CountSpecShape {
    return {
      table: spec.table,
      index: spec.index,
      bounds: bounds(spec.table, spec.index, spec.bounds),
    };
  },
};

export const Columns = {
  encode(cols: ColValues, pending?: () => void): ColumnValue[] {
    const entries = Array.isArray(cols) ? cols : Object.entries(cols);
    return entries.map(([name, value]) => {
      if (pendingColumn(value)) pending?.();
      return { name, ...tagged(value, true) };
    });
  },
};

export const Op = {
  encode(op: MergeOp): MergeOpShape {
    switch (op.kind) {
      case "count.add":
        return { ...op, seedJson: RuntimeValue.encode(op.seed) };
      case "field.merge":
        return { ...op, seedJson: RuntimeValue.encode(op.seed), update: new Uint8Array(op.update) };
      case "set.add":
      case "set.delete":
        return {
          field: op.field,
          id: op.id,
          kind: op.kind,
          seedJson: RuntimeValue.encode(op.seed),
          table: op.table,
          valueJson: RuntimeValue.encode(op.value),
        };
      case "text.splice":
        return { ...op, seedJson: RuntimeValue.encode(op.seed) };
    }
  },
};

/** The batch as the artifact commits it, and whether any of it awaits the commit timestamp. */
export const Batch = {
  encode(batch: WriteBatch): { shape: WriteBatchShape; pendingCommitTs: boolean } {
    let pending = batch.pendingCommitTs === true;
    const shape: WriteBatchShape = {
      docWrites: batch.docWrites.map((docWrite) => {
        let pendingCommitTs =
          docWrite.pendingCommitTs === true || RuntimeValue.pending(docWrite.data);
        const cols = Columns.encode(docWrite.cols, () => {
          pendingCommitTs = true;
        });
        if (pendingCommitTs) pending = true;
        return {
          table: docWrite.table,
          id: docWrite.id,
          data: docData(docWrite.data),
          cols,
          creationTime: docWrite.creationTime,
          ...(pendingCommitTs ? { pendingCommitTs: true as const } : {}),
        };
      }),
      mergeOps: (batch.mergeOps ?? []).map((entry) => Op.encode(entry)),
      mergeRestores: (batch.mergeRestores ?? []).map((restore: MergeRestore): MergeRestoreShape =>
        "clear" in restore ? restore : { ...restore, bytes: new Uint8Array(restore.bytes) },
      ),
      deletes: batch.deletes,
      localFieldWrites: (batch.localFieldWrites ?? []).map((write) => {
        const pendingCommitTs = write.pendingCommitTs === true || RuntimeValue.pending(write.value);
        if (pendingCommitTs) pending = true;
        return {
          table: write.table,
          id: write.id,
          field: write.field,
          valueJson: RuntimeValue.encode(write.value),
          ...(pendingCommitTs ? { pendingCommitTs: true as const } : {}),
        };
      }),
      localFieldDeletes: batch.localFieldDeletes ?? [],
      freshIds: batch.freshIds ?? [],
      dataOnlyIds: batch.dataOnlyIds ?? [],
      idMappings: (batch.idMappings ?? []).map((entry) => Mapping.encode(entry)),
      schedules: (batch.schedules ?? []).map((entry) => Job.encode(entry)),
    };
    return { shape, pendingCommitTs: pending };
  },
};

export const Options = {
  mutation(options?: CommitOptions): {
    mutationArgs?: string;
    mutationIsFresh?: boolean;
    mutationId?: string;
    mutationName?: string;
    mutationResult?: string;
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
  },
  encode(options?: CommitOptions, batchHasCommitTs = false): CommitOptionsShape | undefined {
    if (!options && !batchHasCommitTs) return undefined;
    if (!options) return { commitTs: true };
    const push =
      options.source === "local" && (options.mutation === "terminal" || options.mutation === "push")
        ? options.push
        : undefined;
    return {
      ...(options.commitTs === true || batchHasCommitTs ? { commitTs: true } : {}),
      includeChanges: options.changes === "include",
      ...Options.mutation(options),
      ...(options.mutationResultCommitTs === true ? { mutationResultCommitTs: true as const } : {}),
      pushEnvelopeJson: push?.json,
      pushEnvelopeNowMs: push?.nowMs,
      ...(push?.afterImagesCommitTs === true ? { pushAfterImagesCommitTs: true as const } : {}),
      source: options.source,
    };
  },
};

export const Commit = {
  decode(input: unknown): CommitResult {
    const result = fields(input, "commit result");
    const mergeOps = optional(result.mergeOps, (ops) =>
      list(ops, "commit merge ops").map((entry) => Commit.wireOp(entry)),
    );
    return {
      changedTables: list(result.changedTables, "changed tables").map((table) =>
        text(table, "changed table"),
      ),
      changes:
        optional(result.changes, (changes) =>
          list(changes, "changes").map((entry) => Commit.change(entry)),
        ) ?? [],
      commitSeq: count(result.commitSeq, "commitSeq"),
      ...(absent(result.commitTs)
        ? {}
        : { commitTs: commitTs(text(result.commitTs, "commit timestamp")) }),
      ...(mergeOps !== undefined && mergeOps.length > 0 ? { mergeOps } : {}),
    };
  },
  seq(input: unknown): number {
    return count(input, "commitSeq");
  },
  wireOp(input: unknown): CommitMergeWireOp {
    const op = fields(input, "merge wire op");
    let intent: unknown = op.intent;
    if (typeof op.intentJson === "string") {
      try {
        intent = JSON.parse(op.intentJson);
      } catch {
        throw new Error("merge wire intent is not JSON");
      }
    }
    return {
      effectId: text(op.effectId, "merge wire operation effectId"),
      actorId: actorId(op.actorId, "merge wire operation actorId"),
      table: text(op.table, "merge wire operation table"),
      rowId: text(op.rowId, "merge wire operation rowId"),
      field: text(op.field, "merge wire operation field"),
      kind: kind(op.kind, "merge wire op"),
      payload: text(op.payload, "merge wire operation payload"),
      hash: text(op.hash, "merge wire operation hash"),
      intent: mergeIntent(intent),
    };
  },
  change(input: unknown): StorageRowChange {
    const change = fields(input, "row change");
    const id = text(change.id, "row change id");
    const table = text(change.table, "row change table");
    if (change.op === "delete") return { id, op: "delete", table };
    if (change.op !== "write")
      throw new Error(`unknown storage row change op: ${String(change.op)}`);
    const row = record(typeof change.row === "string" ? JSON.parse(change.row) : change.row);
    if (row === undefined) throw new Error(`storage row change for ${table}:${id} is missing row`);
    RuntimeValue.revive(row);
    RuntimeValue.settled(row, "persisted storage row");
    return { id, op: "write", row, table };
  },
};

export const Mutation = {
  decode(input: unknown): MutationRecord {
    const entry = fields(input, "mutation record");
    if (entry.status !== "accepted" && entry.status !== "committed" && entry.status !== "failed")
      throw new Error("storage mutation record status is invalid");
    return {
      commitSeq: optional(entry.commitSeq, (seq) => count(seq, "mutation commitSeq")),
      error: optional(entry.error, (error) => text(error, "mutation error")),
      mutationId: text(entry.mutationId, "mutation record mutationId"),
      result: optional(entry.result, (result) => text(result, "mutation result")),
      status: entry.status,
    };
  },
};

export const Deleted = {
  decode(input: unknown): { commitsDeleted: number; mutationsDeleted: number } {
    const result = fields(input, "ledger delete");
    return {
      commitsDeleted: count(result.commitsDeleted, "commits deleted"),
      mutationsDeleted: count(result.mutationsDeleted, "mutations deleted"),
    };
  },
};

export const Manifest = {
  decode(input: unknown): MergeManifest | undefined {
    if (absent(input)) return undefined;
    const manifest = fields(input, "merge manifest");
    const checkpoint = record(manifest.checkpoint);
    const throughCursor = optional(checkpoint?.throughCursor, (cursor) =>
      text(cursor, "merge manifest checkpoint cursor"),
    );
    return {
      table: text(manifest.table, "merge manifest table"),
      rowId: text(manifest.rowId, "merge manifest rowId"),
      field: text(manifest.field, "merge manifest field"),
      kind: kind(manifest.kind, "merge manifest"),
      epoch: count(manifest.epoch, "merge manifest epoch"),
      version: count(manifest.version, "merge manifest version"),
      frontier: bytes(manifest.frontier, "merge manifest frontier"),
      acceptedFrontier: bytes(manifest.acceptedFrontier, "merge manifest accepted frontier"),
      ...(absent(manifest.acceptedCursor)
        ? {}
        : { acceptedCursor: text(manifest.acceptedCursor, "merge manifest accepted cursor") }),
      ...(checkpoint === undefined
        ? {}
        : {
            checkpoint: {
              hash: text(checkpoint.hash, "merge manifest checkpoint hash"),
              ...(throughCursor === undefined ? {} : { throughCursor }),
            },
          }),
      held: manifest.held !== false,
    };
  },
};

export const Checkpoint = {
  decode(input: unknown): MergeCheckpoint | undefined {
    if (absent(input)) return undefined;
    const checkpoint = fields(input, "merge checkpoint");
    return {
      table: text(checkpoint.table, "merge checkpoint table"),
      rowId: text(checkpoint.rowId, "merge checkpoint rowId"),
      field: text(checkpoint.field, "merge checkpoint field"),
      kind: kind(checkpoint.kind, "merge checkpoint"),
      epoch: count(checkpoint.epoch, "merge checkpoint epoch"),
      hash: text(checkpoint.hash, "merge checkpoint hash"),
      ...(absent(checkpoint.throughCursor)
        ? {}
        : { throughCursor: text(checkpoint.throughCursor, "merge checkpoint cursor") }),
      createdTime: count(checkpoint.createdTime, "merge checkpoint created time"),
      bytes: bytes(checkpoint.bytes, "merge checkpoint bytes"),
    };
  },
};

export const Effect = {
  decode(input: unknown): MergeEffect | undefined {
    if (absent(input)) return undefined;
    const effect = fields(input, "merge effect");
    if (
      effect.status !== "pending" &&
      effect.status !== "accepted" &&
      effect.status !== "applied" &&
      effect.status !== "rejected"
    )
      throw new Error("storage merge effect status is invalid");
    const intent =
      typeof effect.intentJson === "string" ? JSON.parse(effect.intentJson) : effect.intent;
    return {
      effectId: text(effect.effectId, "merge effect id"),
      ...(absent(effect.actorId)
        ? {}
        : { actorId: actorId(effect.actorId, "merge effect actorId") }),
      table: text(effect.table, "merge effect table"),
      rowId: text(effect.rowId, "merge effect rowId"),
      field: text(effect.field, "merge effect field"),
      kind: kind(effect.kind, "merge effect"),
      epoch: count(effect.epoch, "merge effect epoch"),
      hash: text(effect.hash, "merge effect hash"),
      ...(absent(intent) ? {} : { intent: mergeIntent(intent) }),
      status: effect.status,
      ...(absent(effect.cursor) ? {} : { cursor: text(effect.cursor, "merge effect cursor") }),
      createdTime: count(effect.createdTime, "merge effect created time"),
      bytes: bytes(effect.bytes, "merge effect bytes"),
    };
  },
  page(input: unknown): MergeEffectPage {
    const page = fields(input, "merge effect page");
    const cursor = optional(page.cursor, effectCursor);
    return {
      entries: list(page.entries, "merge effect entries").flatMap((entry) => {
        const effect = Effect.decode(entry);
        return effect === undefined ? [] : [effect];
      }),
      ...(cursor === undefined ? {} : { cursor }),
      isDone: flag(page.isDone, "merge effect page done"),
    };
  },
};

export const Materialization = {
  decode(input: unknown): MergeRevisionSnapshot[] {
    return list(input, "merge materialization").map((entry) => {
      const value = fields(entry, "merge materialization");
      return {
        field: text(value.field, "merge materialization field"),
        kind: kind(value.kind, "merge materialization"),
        bytes: new Uint8Array(bytes(value.bytes, "merge materialization bytes")).buffer,
        hash: text(value.hash, "merge materialization hash"),
      };
    });
  },
};

export const Observation = {
  decode(payload: unknown): MergeObservation | undefined {
    if (absent(payload)) return undefined;
    const envelope = fields(JSON.parse(text(payload, "merge observation")), "merge observation");
    const observation = fields(envelope.observation, "merge observation table");
    for (const [id, container] of Object.entries(observation)) {
      const containerKind = record(container)?.kind;
      if (containerKind === undefined) {
        throw new Error(`storage merge observation container ${id} is not an object`);
      }
      if (
        containerKind !== "register" &&
        containerKind !== "count" &&
        containerKind !== "set" &&
        containerKind !== "map" &&
        containerKind !== "sequence" &&
        containerKind !== "text" &&
        containerKind !== "tree"
      ) {
        throw new Error(`storage merge observation container ${id} has invalid kind`);
      }
    }
    return {
      kind: kind(envelope.kind, "merge observation"),
      epoch: count(envelope.epoch, "merge observation epoch"),
      version: count(envelope.version, "merge observation version"),
      observation: structuredClone(observation),
    };
  },
};

export const Value = {
  decode(payload: unknown): unknown {
    return absent(payload) ? undefined : RuntimeValue.decode(text(payload, "merge value"));
  },
};

export const Execution = {
  decode(input: unknown): MergeAuthorExecution {
    const executed = fields(input, "field author execution");
    return {
      groupId: token(executed.groupId, "field author group"),
      result: structuredClone(executed.result),
      update: Uint8Array.from(bytes(executed.update, "field author update")),
    };
  },
};

export const Visibility = {
  decode(input: unknown): MergeVisibilityGroup {
    const encoded = fields(input, "field visibility group");
    return {
      groupId: token(encoded.groupId, "field visibility group"),
      operationId: token(encoded.operationId, "field visibility operation"),
      update: Uint8Array.from(bytes(encoded.update, "field visibility update")),
    };
  },
};

export const Changes = {
  decode(input: unknown): MergeChangePage {
    const page = fields(input, "field change page");
    return {
      page: list(page.page, "field change page"),
      isDone: flag(page.isDone, "field change page done"),
      continueCursor: text(page.continueCursor, "field change page cursor"),
    };
  },
};

export const Mapping = {
  encode(mapping: IdMapping): IdMappingShape {
    return {
      table: mapping.table,
      localId: mapping.localId,
      convexId: "convexId" in mapping ? mapping.convexId : undefined,
      state: mapping.mapping,
      createdTime: mapping.createdTime,
      updatedTime: mapping.updatedTime,
    };
  },
  decode(input: unknown): IdMapping {
    const mapping = fields(input, "id mapping");
    const base = {
      table: text(mapping.table, "id mapping table"),
      localId: text(mapping.localId, "id mapping localId"),
      createdTime: count(mapping.createdTime, "id mapping createdTime"),
      updatedTime: count(mapping.updatedTime, "id mapping updatedTime"),
    };
    const convexId = optional(mapping.convexId, (id) => text(id, "id mapping convexId"));
    if (mapping.state === "local") {
      if (convexId !== undefined) throw new Error("local ID mapping cannot contain convexId");
      return { ...base, mapping: "local" };
    }
    if (mapping.state === "mapped") {
      if (convexId === undefined) throw new Error("mapped ID mapping requires convexId");
      return { ...base, mapping: "mapped", convexId };
    }
    if (mapping.state !== "deleted") throw new Error("storage id mapping state is invalid");
    return { ...base, mapping: "deleted", ...(convexId === undefined ? {} : { convexId }) };
  },
  maybe(input: unknown): IdMapping | undefined {
    return optional(input, (mapping) => Mapping.decode(mapping));
  },
};

export const Result = {
  decode(input: unknown): ResultEntry | undefined {
    if (absent(input)) return undefined;
    const entry = fields(input, "result entry");
    const skeleton = bytes(entry.skeleton, "result skeleton");
    const paths = bytes(entry.paths, "result paths");
    return {
      key: text(entry.key, "result key"),
      function: text(entry.function, "result function"),
      args: text(entry.args, "result args"),
      schemaHash: text(entry.schemaHash, "result schema hash"),
      moduleHash: text(entry.moduleHash, "result module hash"),
      skeleton: new Uint8Array(skeleton.buffer, skeleton.byteOffset, skeleton.byteLength),
      paths: new Uint8Array(paths.buffer, paths.byteOffset, paths.byteLength),
      skeletonHash: text(entry.skeletonHash, "result skeleton hash"),
      clock: count(entry.clock, "result clock"),
    };
  },
};

export const File = {
  encode(metadata: FileMetadata): FileMetadataShape {
    return {
      storageId: metadata.storageId,
      sha256: metadata.sha256,
      size: metadata.size,
      contentType: metadata.contentType,
      source: metadata.source,
      createdTime: metadata.createdTime,
      updatedTime: metadata.updatedTime,
    };
  },
  store(input: FileStore): { bytes: Uint8Array; metadata: FileMetadataShape } {
    return { bytes: input.bytes, metadata: File.encode(input.metadata) };
  },
  decode(input: unknown): FileMetadata | undefined {
    if (absent(input)) return undefined;
    const metadata = fields(input, "file metadata");
    return {
      storageId: text(metadata.storageId, "file storageId"),
      sha256: text(metadata.sha256, "file sha256"),
      size: count(metadata.size, "file size"),
      contentType: optional(metadata.contentType, (type) => text(type, "file content type")),
      source: optional(metadata.source, (source) => text(source, "file source")),
      createdTime: count(metadata.createdTime, "file createdTime"),
      updatedTime: count(metadata.updatedTime, "file updatedTime"),
    };
  },
};

export const Upload = {
  encode(upload: PendingUpload): PendingUploadShape {
    const claimed = upload.lease === "claimed" ? upload : undefined;
    return {
      localStorageId: upload.localStorageId,
      sha256: upload.sha256,
      size: upload.size,
      contentType: upload.contentType,
      state: upload.lease,
      owner: claimed?.owner,
      leaseUntil: claimed?.leaseUntil,
      createdTime: upload.createdTime,
      updatedTime: upload.updatedTime,
    };
  },
  decode(input: unknown): PendingUpload | undefined {
    if (absent(input)) return undefined;
    const upload = fields(input, "pending upload");
    const base = {
      localStorageId: text(upload.localStorageId, "upload localStorageId"),
      sha256: text(upload.sha256, "upload sha256"),
      size: count(upload.size, "upload size"),
      contentType: optional(upload.contentType, (type) => text(type, "upload content type")),
      createdTime: count(upload.createdTime, "upload createdTime"),
      updatedTime: count(upload.updatedTime, "upload updatedTime"),
    };
    const owner = optional(upload.owner, (owner) => text(owner, "upload owner"));
    const leaseUntil = optional(upload.leaseUntil, (until) => count(until, "upload leaseUntil"));
    if (upload.state === "pending" && owner === undefined && leaseUntil === undefined) {
      return { ...base, lease: "pending" };
    }
    if (upload.state === "claimed" && owner !== undefined && leaseUntil !== undefined) {
      return { ...base, lease: "claimed", owner, leaseUntil };
    }
    throw new Error(`Invalid upload lease for state ${String(upload.state)}.`);
  },
  list(input: unknown): PendingUpload[] {
    return list(input, "pending uploads").flatMap((entry) => {
      const upload = Upload.decode(entry);
      return upload === undefined ? [] : [upload];
    });
  },
};

export const Job = {
  encode(job: ScheduledJob): ScheduledJobShape {
    return {
      jobId: job.jobId,
      kind: job.kind,
      name: job.name,
      args: job.args,
      dueTime: job.dueTime,
      state: job.state,
      leaseUntil: job.state === "running" ? job.leaseUntil : undefined,
      createdTime: job.createdTime,
      updatedTime: job.updatedTime,
    };
  },
  decode(input: unknown): ScheduledJob | undefined {
    if (absent(input) || input === false) return undefined;
    const job = fields(input, "scheduled job");
    const base = {
      jobId: text(job.jobId, "scheduled jobId"),
      kind: scheduledKind(job.kind),
      name: text(job.name, "scheduled name"),
      args: text(job.args, "scheduled args"),
      dueTime: count(job.dueTime, "scheduled dueTime"),
      createdTime: count(job.createdTime, "scheduled createdTime"),
      updatedTime: count(job.updatedTime, "scheduled updatedTime"),
    };
    const leaseUntil = optional(job.leaseUntil, (until) => count(until, "scheduled leaseUntil"));
    const state = scheduledState(job.state);
    if (state === "running" && leaseUntil !== undefined) {
      return { ...base, state: "running", leaseUntil };
    }
    if (state !== "running" && leaseUntil === undefined) return { ...base, state };
    throw new Error(`Invalid scheduled lease for state ${state}.`);
  },
  list(input: unknown): ScheduledJob[] {
    return list(input, "scheduled jobs").flatMap((entry) => {
      const job = Job.decode(entry);
      return job === undefined ? [] : [job];
    });
  },
};

function scheduledKind(value: unknown): ScheduledFunctionKind {
  if (value === "mutation" || value === "action") return value;
  throw new Error("storage scheduled job kind is invalid");
}

function scheduledState(value: unknown): ScheduledState {
  if (
    value === "pending" ||
    value === "running" ||
    value === "complete" ||
    value === "canceled" ||
    value === "failed"
  )
    return value;
  throw new Error(`storage scheduled job state is invalid: ${String(value)}`);
}

export const Head = {
  decode(input: unknown): DirtyHeadDebug {
    const head = fields(input, "dirty head");
    if (head.op !== "write" && head.op !== "delete")
      throw new Error("storage dirty head op is invalid");
    return {
      table: text(head.table, "dirty head table"),
      id: text(head.id, "dirty head id"),
      op: head.op,
      firstCommitSeq: count(head.firstCommitSeq, "dirty head firstCommitSeq"),
      updatedCommitSeq: count(head.updatedCommitSeq, "dirty head updatedCommitSeq"),
      createdTime: count(head.createdTime, "dirty head createdTime"),
      updatedTime: count(head.updatedTime, "dirty head updatedTime"),
      serverDocumentId: optional(head.serverDocumentId, (id) => text(id, "dirty head server id")),
      baseProjectionHash: optional(head.baseProjectionHash, (hash) =>
        text(hash, "dirty head projection hash"),
      ),
      baseRootId: optional(head.baseRootId, (id) => text(id, "dirty head root id")),
      baseNodeId: optional(head.baseNodeId, (id) => text(id, "dirty head node id")),
      logicalClock: count(head.logicalClock, "dirty head logical clock"),
    };
  },
  list(input: unknown): DirtyHeadDebug[] {
    return list(input, "dirty heads").map((head) => Head.decode(head));
  },
};

export const Projection = {
  decode(input: unknown): RemoteDocDebug | undefined {
    if (absent(input)) return undefined;
    const state = fields(input, "projection");
    return {
      table: text(state.table, "projection table"),
      localDocumentId: text(state.localDocumentId, "projection local id"),
      currentRevId: text(state.currentRevId, "projection rev id"),
      serverDocumentId: text(state.serverDocumentId, "projection server id"),
      projectionHash: text(state.projectionHash, "projection hash"),
      currentRootId: optional(state.currentRootId, (id) => text(id, "projection root id")),
      currentNodeId: optional(state.currentNodeId, (id) => text(id, "projection node id")),
      serverBase: optional(state.serverBase, (base) => text(base, "projection server base")),
      logicalClock: count(state.logicalClock, "projection logical clock"),
      updatedTime: count(state.updatedTime, "projection updatedTime"),
    };
  },
};

export const Members = {
  decode(payload: unknown): Array<{ serverDocumentId: string; table: string }> {
    return list(JSON.parse(text(payload, "members")), "members").map((member) => {
      const { serverDocumentId, table } = fields(member, "member");
      return {
        serverDocumentId: text(serverDocumentId, "member id"),
        table: text(table, "member table"),
      };
    });
  },
};

export const Identity = {
  decode(payload: unknown): { identity: UserIdentity | null; identityKey: string } {
    const stored = json(payload, "identity");
    return {
      identity: userIdentity(stored.identity, "identity"),
      identityKey: text(stored.identityKey, "identity key"),
    };
  },
  remote(payload: unknown): RemoteIdentity {
    const accepted = json(payload, "remote identity");
    return {
      identity: userIdentity(accepted.identity, "remote identity"),
      ...(typeof accepted.identityKey === "string" ? { identityKey: accepted.identityKey } : {}),
      contractId: text(accepted.contractId, "remote identity contract"),
    };
  },
};

export const Tick = {
  decode(input: unknown): RemoteTick {
    const tick = fields(input, "remote tick");
    const number = (name: string): number => {
      const value = tick[name];
      if (typeof value !== "number") throw new Error(`storage remote tick ${name} is not a number`);
      return value;
    };
    const pending = record(tick.pending);
    return {
      ...(typeof tick.connected === "boolean" ? { connected: tick.connected } : {}),
      changedTables: list(tick.changedTables, "tick tables").map((table) =>
        text(table, "tick table"),
      ),
      rowsApplied: number("rowsApplied"),
      pullAttempted: number("pullAttempted"),
      pullChangesApplied: number("pullChangesApplied"),
      pullSnapshots: number("pullSnapshots"),
      pushAccepted: number("pushAccepted"),
      pushAttempted: number("pushAttempted"),
      pushConflicts: number("pushConflicts"),
      pushRebases: number("pushRebases"),
      received: number("received"),
      reconnected: flag(tick.reconnected, "tick reconnected"),
      pushed: number("pushed"),
      pushFailed: number("pushFailed"),
      retainedRevisions: reroots(tick.retainedRevisions, "tick revisions"),
      settlements: list(tick.settlements, "tick settlements").map(settlement),
      sent: number("sent"),
      storeJobs: number("storeJobs"),
      storeWaitMs: number("storeWaitMs"),
      turnMs: number("turnMs"),
      pushHostedMsMax: number("pushHostedMsMax"),
      receiveMs: number("receiveMs"),
      settleMs: number("settleMs"),
      dispatchMs: number("dispatchMs"),
      planMs: number("planMs"),
      pageWriteMs: number("pageWriteMs"),
      hostedWaitMs: number("hostedWaitMs"),
      pullDiagnostics: number("pullDiagnostics"),
      ...(typeof tick.pullError === "string" ? { pullError: tick.pullError } : {}),
      ...(typeof tick.pushError === "string" ? { pushError: tick.pushError } : {}),
      changedResults: list(tick.changedResults, "tick results").map((key) =>
        text(key, "tick result"),
      ),
      ...(pending === undefined
        ? {}
        : {
            pending: {
              inflight: count(pending.inflight, "tick pending inflight"),
              mutations: count(pending.mutations, "tick pending mutations"),
              refused: count(pending.refused, "tick pending refused"),
              scope: count(pending.scope, "tick pending scope"),
              settlements: count(pending.settlements, "tick pending settlements"),
              uploads: count(pending.uploads, "tick pending uploads"),
            },
          }),
      ...(typeof tick.storeWrites === "number" ? { storeWrites: tick.storeWrites } : {}),
    };
  },
  push(input: unknown): RemoteDocPushWire {
    const pushed = fields(input, "remote doc push");
    if (pushed.state !== "blocked" && pushed.state !== "settled" && pushed.state !== "stale")
      throw new Error("storage remote doc push state is invalid");
    return {
      ...(typeof pushed.actorQueueDepth === "number"
        ? { actorQueueDepth: pushed.actorQueueDepth }
        : {}),
      ...(typeof pushed.actorQueueMs === "number" ? { actorQueueMs: pushed.actorQueueMs } : {}),
      state: pushed.state,
      tick: Tick.decode(pushed.tick),
    };
  },
};

export const Step = {
  decode(payload: unknown): CandidateStep {
    const { done, records } = fields(JSON.parse(text(payload, "migration step")), "migration step");
    return {
      done: flag(done, "migration step done"),
      records: count(records, "migration step records"),
    };
  },
};

export const Candidate = {
  decode(payload: unknown): StoreSetupCandidate {
    const prepared = fields(
      JSON.parse(text(payload, "migration candidate")),
      "migration candidate",
    );
    const generation = (value: unknown, what: string): number => {
      const found = count(value, what);
      if (found < 0) throw new Error(`storage ${what} is negative`);
      return found;
    };
    const cleanup = optional(prepared.cleanupGeneration, (value) =>
      generation(value, "cleanup generation"),
    );
    const sourceSchema = record(prepared.sourceSchema);
    if (sourceSchema === undefined) throw new Error("storage source schema is not an object");
    return {
      activeGeneration: generation(prepared.activeGeneration, "active generation"),
      generation: generation(prepared.candidateGeneration, "candidate generation"),
      ...(cleanup === undefined ? {} : { cleanupGeneration: cleanup }),
      required: flag(prepared.required, "required"),
      resumed: flag(prepared.resumed, "resumed"),
      setupComplete: flag(prepared.setupComplete, "setup complete"),
      sourceSchema: Schema.decode(sourceSchema),
      deletedGenerations: list(prepared.deletedGenerations, "deleted generations").map((entry) =>
        generation(entry, "deleted generation"),
      ),
    };
  },
};

/** The store's own StoreSchema JSON: what it wrote at setup, read back whole. */
export const Schema = {
  decode(value: Record<string, unknown>): StoreSchema {
    const names = (entries: unknown, what: string): string[] =>
      list(entries, what).map((entry) => text(entry, what));
    const tables = list(value.tables, "schema tables").map((table): TableDef => {
      const def = fields(table, "schema table");
      const name = text(def.name, "schema table name");
      if (def.placement !== "replicated" && def.placement !== "device")
        throw new Error(`storage schema table ${name} placement is invalid`);
      const columns = list(def.columns, "schema columns").map((column): ColumnDef => {
        const found = fields(column, "schema column");
        const field = optional(found.field, (value) => text(value, "schema column field"));
        return {
          name: text(found.name, "schema column name"),
          ...(field === undefined ? {} : { field }),
        };
      });
      const indexes = list(def.indexes, "schema indexes").map((index): IndexDef => {
        const found = fields(index, "schema index");
        return {
          name: text(found.name, "schema index name"),
          fields: names(found.fields, "schema index fields"),
          ...(absent(found.columns) ? {} : { columns: names(found.columns, "schema index") }),
        };
      });
      const mergeFields = optional(def.mergeFields, (entries) =>
        list(entries, "schema merge fields").map((entry): MergeFieldDef => {
          const found = fields(entry, "schema merge field");
          const field = text(found.field, "schema merge field name");
          const optionalField = found.optional === true ? { optional: true as const } : {};
          switch (found.kind) {
            case "text":
            case "count":
              return { kind: found.kind, field, ...optionalField };
            case "doc":
              return {
                kind: "doc",
                projection: validator(found.projection),
                field,
                ...optionalField,
              };
            case "set":
              return { kind: "set", member: validator(found.member), field, ...optionalField };
            default:
              throw new Error(`storage schema merge field ${field} kind is invalid`);
          }
        }),
      );
      const localFields = optional(def.localFields, (entries) =>
        list(entries, "schema local fields").map((entry): LocalFieldDef => {
          const found = fields(entry, "schema local field");
          return {
            field: text(found.field, "schema local field name"),
            ...(absent(found.validator) ? {} : { validator: validator(found.validator) }),
          };
        }),
      );
      return {
        name,
        placement: def.placement,
        columns,
        ...(mergeFields === undefined ? {} : { mergeFields }),
        ...(localFields === undefined ? {} : { localFields }),
        ...(absent(def.document) ? {} : { document: validator(def.document) }),
        indexes,
      };
    });
    return {
      hash: text(value.hash, "schema hash"),
      ...(typeof value.setupHash === "string" ? { setupHash: value.setupHash } : {}),
      tables,
    };
  },
};

/** A validator the store persisted: `ValidatorJSON` is the JSON the schema serialized. */
function validator(value: unknown): ValidatorJSON {
  const found = fields(value, "schema validator");
  switch (found.type) {
    case "null":
    case "number":
    case "bigint":
    case "commitTs":
    case "boolean":
    case "string":
    case "bytes":
    case "any":
      return { type: found.type };
    case "literal":
      return { type: "literal", value: jsonValue(found.value) };
    case "id":
      return { type: "id", tableName: text(found.tableName, "schema id validator table") };
    case "array":
      return { type: "array", value: validator(found.value) };
    case "record":
      return { type: "record", keys: recordKey(found.keys), values: recordValue(found.values) };
    case "object":
      return {
        type: "object",
        value: Object.fromEntries(
          Object.entries(fields(found.value, "schema object validator")).map(([name, field]) => [
            name,
            objectField(field),
          ]),
        ),
      };
    case "union":
      return { type: "union", value: list(found.value, "schema union validator").map(validator) };
    default:
      throw new Error(`storage schema validator type is invalid: ${String(found.type)}`);
  }
}

function recordKey(value: unknown): RecordKeyValidatorJSON {
  const found = fields(value, "schema record key validator");
  switch (found.type) {
    case "string":
      return { type: "string" };
    case "id":
      return { type: "id", tableName: text(found.tableName, "schema record key table") };
    case "union":
      return { type: "union", value: list(found.value, "schema record key union").map(recordKey) };
    default:
      throw new Error("storage schema record key validator type is invalid");
  }
}

function recordValue(value: unknown): RecordValueValidatorJSON {
  const found = fields(value, "schema record value");
  if (found.optional !== false) throw new Error("storage schema record value cannot be optional");
  return { fieldType: validator(found.fieldType), optional: false };
}

function objectField(value: unknown): ObjectFieldType {
  const found = fields(value, "schema object field");
  return {
    fieldType: validator(found.fieldType),
    optional: flag(found.optional, "schema object field optional"),
  };
}

/** JSON the store wrote back is JSON; the decoder only refuses what JSON cannot hold. */
function jsonValue(value: unknown): JSONValue {
  if (value === null || typeof value === "string" || typeof value === "boolean") return value;
  if (typeof value === "number" && Number.isFinite(value)) return value;
  if (Array.isArray(value)) return value.map(jsonValue);
  const found = record(value);
  if (found !== undefined) {
    return Object.fromEntries(Object.entries(found).map(([key, item]) => [key, jsonValue(item)]));
  }
  throw new Error("storage schema literal is not JSON");
}

export const Text = {
  decode(payload: unknown, what: string): string {
    return text(payload, what);
  },
  maybe(payload: unknown, what: string): string | undefined {
    return optional(payload, (value) => text(value, what));
  },
};

export const Flag = {
  decode(payload: unknown, what: string): boolean {
    return flag(payload, what);
  },
};

export const Count = {
  maybe(payload: unknown, what: string): number | undefined {
    return optional(payload, (value) => count(value, what));
  },
};

export const Bytes = {
  maybe(payload: unknown, what: string): Uint8Array | null {
    if (absent(payload)) return null;
    const found = bytes(payload, what);
    return new Uint8Array(found.buffer, found.byteOffset, found.byteLength);
  },
};

export const Mappings = {
  decode(input: unknown): IdMapping[] {
    return list(input, "id mappings").map((mapping) => Mapping.decode(mapping));
  },
};
