import { record } from "../lib/record";
import { Value as RuntimeValue } from "../runtime/value";
import type { StoreSetupCandidate } from "./setup";
import type { BindingCommitResult, BindingMaterialization, BindingPage } from "./native";
import type {
  Bound,
  ColValue,
  ColValues,
  CommitOptions,
  CommitResult,
  CountSpec,
  DocPage,
  IdMapping,
  KeyPage,
  MergeAuthorExecution,
  MergeFieldKind,
  MergeOp,
  MergeRestore,
  MergeRevisionSnapshot,
  ReadSpec,
  StorageRowChange,
  StoredDoc,
  WriteBatch,
} from "./types";
import { pendingColumn } from "./types";

/*
 * What crosses to an artifact and what only it can answer as text. An index value crosses tagged
 * so a bigint and a double stay distinct; a document crosses as its JSON, since its values carry
 * markers only the runtime's codec revives; a batch crosses with its pending commit timestamp
 * flagged so the artifact allocates one. The rest of the artifact's answers arrive typed.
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
  idMappings: BindingIdMapping[];
  schedules?: WriteBatch["schedules"];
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

function checkedI64(value: bigint): bigint {
  const min = -(1n << 63n);
  const max = (1n << 63n) - 1n;
  if (value < min || value > max) throw new Error(`bigint out of i64 range: ${value}`);
  return value;
}

const MAX_DOCUMENT_BYTES = 1024 * 1024;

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

/** A document as the artifact holds it: JSON text whose values the runtime codec revives. */
function storedDoc(value: unknown): StoredDoc {
  const doc = record(value);
  if (doc === undefined) throw new Error("storage document is not an object");
  const { _id, _creationTime } = doc;
  if (typeof _id !== "string" || typeof _creationTime !== "number")
    throw new Error("storage document has no id or creation time");
  RuntimeValue.revive(doc);
  RuntimeValue.settled(doc, "persisted storage document");
  return { ...doc, _id, _creationTime };
}

function revivedFields(value: unknown, what: string): Record<string, unknown> {
  const fields = record(value);
  if (fields === undefined) throw new Error(`storage ${what} is not an object`);
  RuntimeValue.revive(fields);
  RuntimeValue.settled(fields, what);
  return fields;
}

/** JSON the artifact wrote from its own typed value; the binding contract pins its shape. */
export const Json = {
  decode<T>(text: string): T {
    return JSON.parse(text);
  },
  maybe<T>(text: string | null): T | undefined {
    return text === null ? undefined : Json.decode(text);
  },
  value(text: string | null): unknown {
    return text === null ? undefined : RuntimeValue.decode(text);
  },
};

export const Doc = {
  decode(text: string | null): StoredDoc | undefined {
    return text === null ? undefined : storedDoc(JSON.parse(text));
  },
  fields(text: string): Record<string, unknown> {
    return revivedFields(JSON.parse(text), "persisted device fields");
  },
  data(data: Parameters<typeof RuntimeValue.encode>[0]): string {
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
  },
};

export const Page = {
  decode(page: BindingPage): DocPage {
    const docs: unknown[] = Json.decode(page.text);
    const local: Record<string, unknown> | undefined =
      page.localFieldsJson === undefined ? undefined : Json.decode(page.localFieldsJson);
    return {
      docs: docs.map((doc) => storedDoc(doc)),
      cursor: page.cursor ?? null,
      ...(page.versions === undefined ? {} : { versions: page.versions }),
      ...(local === undefined
        ? {}
        : {
            deviceFields: Object.fromEntries(
              Object.entries(local).map(([id, row]) => [
                id,
                revivedFields(row, "persisted device fields"),
              ]),
            ),
          }),
    };
  },
};

export const Keys = {
  decode(page: BindingPage): KeyPage {
    const keys: { ids: string[]; cts: number[] } = Json.decode(page.text);
    return { ids: keys.ids, creationTimes: keys.cts, cursor: page.cursor ?? null };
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
          data: Doc.data(docWrite.data),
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
      schedules: batch.schedules ?? [],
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
  decode(result: BindingCommitResult): CommitResult {
    return {
      changedTables: result.changedTables,
      changes: result.changes.map((change): StorageRowChange => {
        const { id, table } = change;
        if (change.op === "delete") return { id, op: "delete", table };
        if (change.row === undefined)
          throw new Error(`storage row change for ${table}:${id} is missing row`);
        return { id, op: "write", row: revivedFields(JSON.parse(change.row), "row"), table };
      }),
      commitSeq: result.commitSeq,
      ...(result.commitTs === undefined ? {} : { commitTs: checkedI64(BigInt(result.commitTs)) }),
      mergeOps: result.mergeOps,
    };
  },
};

/** An id mapping as the artifact holds it: its state and its optional Convex id, flat. */
export interface BindingIdMapping {
  table: string;
  localId: string;
  convexId?: string;
  state: IdMapping["mapping"];
  createdTime: number;
  updatedTime: number;
}

export const Mapping = {
  encode(mapping: IdMapping): BindingIdMapping {
    const { mapping: state, ...rest } = mapping;
    return { ...rest, state };
  },
  decode(mapping: BindingIdMapping): IdMapping {
    const { state, convexId, ...rest } = mapping;
    if (state === "local") return { ...rest, mapping: "local" };
    if (state === "mapped" && convexId !== undefined)
      return { ...rest, mapping: "mapped", convexId };
    if (state === "deleted")
      return { ...rest, mapping: "deleted", ...(convexId === undefined ? {} : { convexId }) };
    throw new Error(`storage id mapping ${state} carries no convex id`);
  },
};

export const Materialization = {
  decode(values: BindingMaterialization[]): MergeRevisionSnapshot[] {
    return values.map((value) => ({ ...value, bytes: new Uint8Array(value.bytes).buffer }));
  },
};

export const Execution = {
  decode(executed: {
    groupId: MergeAuthorExecution["groupId"];
    result: string;
    update: Uint8Array;
  }): MergeAuthorExecution {
    return {
      groupId: executed.groupId,
      result: Json.decode(executed.result),
      update: Uint8Array.from(executed.update),
    };
  },
};

export const Candidate = {
  decode(text: string): StoreSetupCandidate {
    const { candidateGeneration, ...prepared }: PreparedCandidate = Json.decode(text);
    return { ...prepared, generation: candidateGeneration };
  },
};

type PreparedCandidate = Omit<StoreSetupCandidate, "generation"> & { candidateGeneration: number };
