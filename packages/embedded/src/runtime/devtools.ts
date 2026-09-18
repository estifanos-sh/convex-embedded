import type { GenericDataModel } from "convex/server";
import type { ValidatorJSON } from "convex/values";
import type {
  CommitResult,
  CrdtEffectPage,
  DirtyHeadDebug,
  RuntimeStorageWriter,
  ScheduledJob,
  StoreSchema,
  WriteBatch,
} from "../storage/types";
import { errorMessage } from "../lib/error";
import { decodeFrame } from "../merge/frame";
import { hex } from "../merge/identity";
import { normalizeCopy } from "./codec";
import { createWriter } from "./database";
import { emitDeletes } from "./emit";
import { fullStore, type ServiceStore } from "./service";
import {
  isSystemModuleId,
  toRunnable,
  type FunctionRegistry,
  type RunnableFunction,
  type RuntimeScope,
} from "./registry";

export interface RunnerDevtoolsTable {
  name: string;
  rowCount: number;
  system: boolean;
}

export interface RunnerDevtoolsRows {
  cursor: string | null;
  isDone: boolean;
  rows: Record<string, unknown>[];
  table: string;
}

export interface RunnerDevtoolsSchemaTable {
  indexes: Array<{ fields: string[]; name: string }>;
  name: string;
}

/** Whether the CRDT effect page behind the tail and local counts was read in full. */
export type RunnerDevtoolsCrdtEffectRead =
  | { status: "complete" }
  | { status: "truncated" }
  | { status: "unavailable"; error: string };

export interface RunnerDevtoolsCrdtField {
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "doc" | "set";
  epoch: number;
  version: number;
  acceptedCursor?: string;
  checkpoint?: { bytes?: number; createdTime?: number; hash: string; throughCursor?: string };
  /**
   * When `unavailable` the counts below are zero because the page was never observed, not because
   * it is empty.
   */
  effectRead: RunnerDevtoolsCrdtEffectRead;
  tail: number;
  tailBytes: number;
  pending: number;
  rejected: number;
  /** The held effects the page observed, in local order: what this replica's log looks like. */
  effects: RunnerDevtoolsCrdtEffect[];
}

export interface RunnerDevtoolsCrdtEffect {
  effectId: string;
  status: "pending" | "accepted" | "applied" | "rejected";
  cursor?: string;
  actorId?: string;
  bytes: number;
  /** The group the effect carries and the context it claims; absent for a container of groups. */
  group?: {
    id: string;
    context: Array<{ groupId: string; height: string }>;
    operations: string[];
  };
}

export interface RunnerDevtoolsStorage {
  dirtyHeads: DirtyHeadDebug[];
  files: Record<string, unknown>[];
  idMappings: Record<string, unknown>[];
  projections: Record<string, unknown>[];
  uploads: Record<string, unknown>[];
}

export interface RunnerDevtoolsScheduler {
  jobs: ScheduledJob[];
}

export interface RunnerDevtoolsFunctionArg {
  name: string;
  optional: boolean;
  placeholder: unknown;
  type: string;
}

export interface RunnerDevtoolsFunction {
  args: RunnerDevtoolsFunctionArg[];
  kind: "query" | "mutation" | "action";
  module: string;
  name: string;
  path: string;
  visibility: "public" | "internal";
}

export interface RunnerDevtoolsRuntime {
  role: string;
  tableCount: number;
  cacheEntries?: number;
  cacheServes?: number;
  cacheMisses?: number;
  foreignEvaluations?: number;
}

export interface RunnerDevtoolsSnapshot {
  crdt: RunnerDevtoolsCrdtField[];
  data: RunnerDevtoolsTable[];
  functions: RunnerDevtoolsFunction[];
  runtime: RunnerDevtoolsRuntime;
  scheduler: RunnerDevtoolsScheduler;
  schema: RunnerDevtoolsSchemaTable[];
  storage: RunnerDevtoolsStorage;
}

export type RunnerDevtoolsRequest =
  | { kind: "snapshot" }
  | { kind: "tableCounts"; tables: string[] }
  | { cursor?: string | null; kind: "listRows"; limit?: number; table: string }
  | { fields: Record<string, unknown>; id: string; kind: "patchDocument"; table: string }
  | { id: string; kind: "deleteDocument"; table: string }
  | { kind: "clearData" };

export interface DevtoolsRuntimePorts {
  allTables: ReadonlySet<string>;
  cacheCounters: {
    cacheEntries: ReadonlySet<string>;
    cacheServes: number;
    cacheMisses: number;
    foreignEvaluations: number;
  };
  emit: Parameters<typeof emitDeletes>[0];
  emitCommitEvent(this: void, commit: CommitResult, batch: WriteBatch): void;
  notify(this: void, tables: ReadonlySet<string>): void;
  registry: FunctionRegistry;
  rootScope: RuntimeScope;
  runSpan<T>(this: void, name: string, run: () => Promise<T>): Promise<T>;
  store: RuntimeStorageWriter;
  storeSchema: StoreSchema;
}

export function createDevtoolsInspector(ports: DevtoolsRuntimePorts): {
  deleteDocument(table: string, id: string): Promise<void>;
  handle(request: RunnerDevtoolsRequest): Promise<unknown>;
} {
  const {
    allTables,
    cacheCounters,
    emit,
    emitCommitEvent,
    notify,
    registry,
    rootScope,
    runSpan,
    store,
    storeSchema,
  } = ports;
  async function handleDevtools(request: RunnerDevtoolsRequest): Promise<unknown> {
    switch (request.kind) {
      case "snapshot":
        return devtoolsSnapshot();
      case "tableCounts":
        return devtoolsTableCounts(request.tables);
      case "listRows":
        return devtoolsRows(request.table, request.cursor ?? null, request.limit);
      case "patchDocument":
        return devtoolsPatch(request.table, request.id, request.fields);
      case "deleteDocument":
        return devtoolsDelete(request.table, request.id);
      case "clearData":
        return devtoolsClear();
    }
  }

  const appTables = [...rootScope.schema.values()];

  async function devtoolsSnapshot(): Promise<RunnerDevtoolsSnapshot> {
    const service = fullStore(store);
    const [data, storage, jobs, functions, crdt] = await Promise.all([
      Promise.all(
        appTables.map(async (table) => ({
          name: table.name,
          rowCount: await tableRowCount(table.name),
          system: false,
        })),
      ),
      devtoolsStorage(),
      service.schedule?.read() ?? Promise.resolve([]),
      devtoolsFunctions(),
      devtoolsCrdt(),
    ]);
    return {
      crdt,
      data,
      functions,
      runtime: {
        role: "runtime",
        tableCount: appTables.length,
        cacheEntries: cacheCounters.cacheEntries.size,
        cacheServes: cacheCounters.cacheServes,
        cacheMisses: cacheCounters.cacheMisses,
        foreignEvaluations: cacheCounters.foreignEvaluations,
      },
      scheduler: { jobs },
      schema: appTables.map((table) => ({
        indexes: table.indexes.map((index) => ({ fields: [...index.fields], name: index.name })),
        name: table.name,
      })),
      storage,
    };
  }

  async function devtoolsFunctions(): Promise<RunnerDevtoolsFunction[]> {
    const entries = await Promise.all(
      Object.keys(rootScope.modules).flatMap((moduleId) => {
        if (isSystemModuleId(moduleId)) return [];
        return [
          (async () => {
            const module = await registry.loadModule(rootScope, moduleId);
            return Object.entries(module).flatMap(([name, value]) => {
              const fn = toRunnable(value);
              if (!fn) return [];
              return [
                {
                  args: devtoolsFunctionArgs(fn),
                  kind: fn.kind,
                  module: moduleId,
                  name,
                  path: name === "default" ? moduleId : `${moduleId}:${name}`,
                  visibility: fn.visibility,
                },
              ];
            });
          })(),
        ];
      }),
    );
    return entries.flat().sort((left, right) => left.path.localeCompare(right.path));
  }

  function devtoolsFunctionArgs(fn: RunnableFunction): RunnerDevtoolsFunctionArg[] {
    if (fn.args) {
      return Object.entries(fn.args).map(([name, validator]) => {
        const meta = validator as unknown as {
          isOptional?: string;
          json?: ValidatorJSON;
          kind?: string;
        };
        const json = meta.json ?? ({ type: meta.kind ?? "unknown" } as ValidatorJSON);
        return {
          name,
          optional: meta.isOptional === "optional",
          placeholder: placeholderForValidator(json),
          type: formatValidator(json),
        };
      });
    }
    return argsFromJson(fn.argsJson);
  }

  function argsFromJson(args: ValidatorJSON | undefined): RunnerDevtoolsFunctionArg[] {
    const record = asRecord(args);
    if (record?.type !== "object") return [];
    const fields = asRecord(record.value);
    if (!fields) return [];
    return Object.entries(fields).flatMap(([name, field]) => {
      const fieldRecord = asRecord(field);
      const fieldType = fieldRecord?.fieldType as ValidatorJSON | undefined;
      if (!fieldRecord || !fieldType) return [];
      return [
        {
          name,
          optional: fieldRecord.optional === true,
          placeholder: placeholderForValidator(fieldType),
          type: formatValidator(fieldType),
        },
      ];
    });
  }

  async function devtoolsRows(
    table: string,
    cursor: string | null,
    limit: number | undefined,
  ): Promise<RunnerDevtoolsRows> {
    const pageSize = clampPageSize(limit);
    if (rootScope.schema.has(table)) {
      const page = await store.doc.page.read({
        cursor: cursor ?? undefined,
        order: "asc",
        pageSize,
        table,
      });
      return {
        cursor: page.cursor,
        isDone: page.cursor === null,
        rows: page.docs.map((doc) => normalizeCopy(doc) as Record<string, unknown>),
        table,
      };
    }
    const snapshot = await devtoolsSnapshot();
    const rows =
      table === "_storage"
        ? snapshot.storage.files
        : table === "_id_mappings"
          ? snapshot.storage.idMappings
          : table === "_pending_uploads"
            ? snapshot.storage.uploads
            : table === "_scheduled_jobs"
              ? snapshot.scheduler.jobs.map((job) => normalizeCopy(job) as Record<string, unknown>)
              : undefined;
    if (!rows) throw new Error(`unknown table: ${table}`);
    return pageRows(table, rows, cursor, pageSize);
  }

  async function devtoolsPatch(
    table: string,
    id: string,
    fields: Record<string, unknown>,
  ): Promise<void> {
    if (!rootScope.schema.has(table))
      throw new Error(`devtools patch only supports app table rows: ${table}`);
    if ("_id" in fields || "_creationTime" in fields) {
      throw new Error("devtools patch cannot change system fields.");
    }
    const root = createWriter<GenericDataModel>(
      store,
      rootScope.schema,
      undefined,
      rootScope.schema.get(table)?.placement === "device" ? "device" : "replicated",
    );
    await root.db.patch(table as never, id as never, normalizeCopy(fields) as never);
    await commitDirectWrite(table, root.toBatch());
  }

  async function devtoolsDelete(table: string, id: string): Promise<void> {
    if (!rootScope.schema.has(table)) {
      throw new Error(`devtools delete only supports app table rows: ${table}`);
    }
    await deleteDoc(table, id);
  }

  async function deleteDoc(table: string, id: string): Promise<void> {
    if (!rootScope.schema.has(table)) {
      throw new Error(`document delete only supports app table rows: ${table}`);
    }
    const root = createWriter<GenericDataModel>(
      store,
      rootScope.schema,
      undefined,
      rootScope.schema.get(table)?.placement === "device" ? "device" : "replicated",
    );
    if ((await root.db.get(table as never, id as never)) === null) return;
    await root.db.delete(table as never, id as never);
    await commitDirectWrite(table, root.toBatch());
  }

  async function commitDirectWrite(table: string, batch: WriteBatch): Promise<void> {
    const commit = await runSpan("storage.commit", () =>
      store.commit(
        batch,
        rootScope.schema.get(table)?.placement === "device"
          ? { changes: "omit", source: "device" }
          : { changes: "omit", mutation: "none", source: "local" },
      ),
    );
    emitCommitEvent(commit, batch);
    notify(new Set(commit.changedTables));
  }

  async function devtoolsClear(): Promise<void> {
    const service = fullStore(store);
    if (!service.clear) {
      throw new Error("Convex embedded runtime storage backend does not support clearing data.");
    }
    const deletes = await clearDeletes(store, storeSchema);
    await service.clear();
    emitDeletes(emit, deletes, "local");
    notify(allTables);
  }

  async function devtoolsTableCounts(tables: string[]): Promise<Record<string, number>> {
    const names = [...new Set(tables)].filter((table) => rootScope.schema.has(table));
    return Object.fromEntries(
      await Promise.all(names.map(async (table) => [table, await tableRowCount(table)] as const)),
    );
  }

  async function tableRowCount(table: string): Promise<number> {
    const exact = await store.doc.count.read({ table });
    if (exact !== null) return exact;
    let cursor: string | undefined;
    let count = 0;
    do {
      const page = await store.key.page.read({ cursor, order: "asc", pageSize: 1024, table });
      count += page.ids.length;
      cursor = page.cursor ?? undefined;
    } while (cursor);
    return count;
  }

  async function devtoolsStorage(): Promise<RunnerDevtoolsStorage> {
    const service = fullStore(store);
    const idMappings: Record<string, unknown>[] = [];
    const mapped = appTables.filter((def) => def.placement === "replicated").map((def) => def.name);
    for (const table of [...mapped, "_storage"]) {
      for (const mapping of await service.id.page.read(table)) {
        idMappings.push(normalizeCopy(mapping) as Record<string, unknown>);
      }
    }
    const uploads = service.upload
      ? (await service.upload.read()).map(
          (upload) => normalizeCopy(upload) as Record<string, unknown>,
        )
      : [];
    const dirtyHeads = service.dirtyHeadsDebugRead ? await service.dirtyHeadsDebugRead() : [];
    const projections: Record<string, unknown>[] = [];
    if (service.remoteDocDebugRead) {
      for (const mapping of idMappings) {
        if (typeof mapping.table !== "string" || typeof mapping.localId !== "string") continue;
        const projection = await service.remoteDocDebugRead(mapping.table, mapping.localId);
        if (projection) projections.push(normalizeCopy(projection) as Record<string, unknown>);
      }
    }
    const storageIds = new Set<string>();
    for (const mapping of idMappings) {
      if (mapping.table === "_storage" && typeof mapping.localId === "string") {
        storageIds.add(mapping.localId);
      }
    }
    for (const upload of uploads) {
      if (typeof upload.localStorageId === "string") storageIds.add(upload.localStorageId);
    }
    const files: Record<string, unknown>[] = [];
    if (service.file) {
      for (const storageId of storageIds) {
        const metadata = await service.file.read(storageId);
        if (metadata) files.push(normalizeCopy(metadata) as Record<string, unknown>);
      }
    }
    return { dirtyHeads, files, idMappings, projections, uploads };
  }

  async function devtoolsCrdt(): Promise<RunnerDevtoolsCrdtField[]> {
    const service = fullStore(store);
    const fields: RunnerDevtoolsCrdtField[] = [];
    for (const table of appTables) {
      const declared = table.crdtFields ?? [];
      if (!declared.length || table.placement !== "replicated") continue;
      for (const mapping of await service.id.page.read(table.name)) {
        const rowId = mapping.localId;
        for (const declaration of declared) {
          const manifest = await service.crdt.manifest.read(table.name, rowId, declaration.field);
          if (!manifest) continue;
          const checkpoint = await service.crdt.checkpoint
            .read(table.name, rowId, declaration.field, manifest.epoch)
            .catch(() => undefined);
          const counts = await crdtEffectCounts(
            service,
            table.name,
            rowId,
            declaration.field,
            manifest.epoch,
            manifest.checkpoint?.throughCursor ?? checkpoint?.throughCursor,
          );
          fields.push({
            table: table.name,
            rowId,
            field: declaration.field,
            kind: manifest.kind === "doc" ? ("doc" as const) : manifest.kind,
            epoch: manifest.epoch,
            version: manifest.version,
            ...(manifest.acceptedCursor === undefined
              ? {}
              : { acceptedCursor: manifest.acceptedCursor }),
            ...(manifest.checkpoint === undefined
              ? {}
              : {
                  checkpoint: {
                    hash: manifest.checkpoint.hash,
                    ...(manifest.checkpoint.throughCursor === undefined
                      ? {}
                      : { throughCursor: manifest.checkpoint.throughCursor }),
                    ...(checkpoint === undefined
                      ? {}
                      : {
                          bytes: checkpoint.bytes.byteLength,
                          createdTime: checkpoint.createdTime,
                        }),
                  },
                }),
            ...counts,
          });
        }
      }
    }
    return fields;
  }
  return { deleteDocument: deleteDoc, handle: handleDevtools };
}

const DEVTOOLS_CRDT_EFFECT_PAGE = 256;

/** @internal */
export async function crdtEffectCounts(
  service: ServiceStore,
  table: string,
  rowId: string,
  field: string,
  epoch: number,
  throughCursor: string | undefined,
): Promise<
  Pick<
    RunnerDevtoolsCrdtField,
    "effectRead" | "effects" | "pending" | "rejected" | "tail" | "tailBytes"
  >
> {
  let page: CrdtEffectPage;
  try {
    page = await service.crdt.effect.page.read({
      epoch,
      field,
      limit: DEVTOOLS_CRDT_EFFECT_PAGE,
      rowId,
      table,
    });
  } catch (error) {
    return {
      effectRead: { error: errorMessage(error), status: "unavailable" },
      effects: [],
      pending: 0,
      rejected: 0,
      tail: 0,
      tailBytes: 0,
    };
  }
  let pending = 0;
  let rejected = 0;
  let tail = 0;
  let tailBytes = 0;
  for (const effect of page.entries) {
    if (effect.status === "pending") {
      pending += 1;
      continue;
    }
    if (effect.status === "rejected") {
      rejected += 1;
      continue;
    }
    if (effect.cursor === undefined) continue;
    if (throughCursor !== undefined && effect.cursor <= throughCursor) continue;
    tail += 1;
    tailBytes += effect.bytes.byteLength;
  }
  return {
    effectRead: { status: page.isDone ? "complete" : "truncated" },
    effects: page.entries.map((effect) => ({
      effectId: effect.effectId,
      status: effect.status,
      ...(effect.cursor === undefined ? {} : { cursor: effect.cursor }),
      ...(effect.actorId === undefined ? {} : { actorId: effect.actorId }),
      bytes: effect.bytes.byteLength,
      ...devtoolsGroup(effect.bytes),
    })),
    pending,
    rejected,
    tail,
    tailBytes,
  };
}

function devtoolsGroup(bytes: Uint8Array | ArrayBuffer): Pick<RunnerDevtoolsCrdtEffect, "group"> {
  try {
    const decoded = decodeFrame(bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes));
    return {
      group: {
        id: decoded.group.id,
        context: decoded.context.map((leaf) => ({
          groupId: `${hex(leaf.actor)}:${leaf.counter}`,
          height: leaf.height.toString(),
        })),
        operations: decoded.group.operations.map((operation) =>
          JSON.stringify(operation).slice(0, 600),
        ),
      },
    };
  } catch {
    return {};
  }
}

function clampPageSize(limit: number | undefined): number {
  if (limit === undefined || !Number.isFinite(limit)) return 100;
  return Math.max(1, Math.min(250, Math.floor(limit)));
}

function pageRows(
  table: string,
  rows: Record<string, unknown>[],
  cursor: string | null,
  limit: number,
): RunnerDevtoolsRows {
  const offset = cursor === null ? 0 : Number.parseInt(cursor, 10);
  const start = Number.isFinite(offset) && offset >= 0 ? offset : 0;
  const next = start + limit;
  const page = rows.slice(start, next);
  const nextCursor = next < rows.length ? String(next) : null;
  return { cursor: nextCursor, isDone: nextCursor === null, rows: page, table };
}

async function clearDeletes(
  store: RuntimeStorageWriter,
  schema: StoreSchema,
): Promise<{ id: string; table: string }[]> {
  const deletes: { id: string; table: string }[] = [];
  for (const table of schema.tables) {
    let cursor: string | undefined;
    do {
      const page = await store.key.page.read({
        cursor,
        order: "asc",
        pageSize: 1024,
        table: table.name,
      });
      deletes.push(...page.ids.map((id) => ({ id, table: table.name })));
      cursor = page.cursor ?? undefined;
    } while (cursor);
  }

  const service = fullStore(store);
  const storageIds = new Set<string>();
  for (const mapping of await service.id.page.read("_storage")) {
    storageIds.add(mapping.localId);
    deletes.push({ id: `_storage|${mapping.localId}`, table: "_id_mappings" });
  }
  if (service.upload) {
    for (const upload of await service.upload.read()) {
      storageIds.add(upload.localStorageId);
      deletes.push({ id: upload.localStorageId, table: "_pending_uploads" });
    }
  }
  if (service.file) {
    for (const storageId of storageIds) {
      const metadata = await service.file.read(storageId);
      if (metadata) deletes.push({ id: storageId, table: "_storage" });
    }
  }
  if (service.schedule) {
    for (const job of await service.schedule.read()) {
      deletes.push({ id: job.jobId, table: "_scheduled_jobs" });
    }
  }
  return deletes;
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null
    ? (value as Record<string, unknown>)
    : undefined;
}

function formatValidator(validator: ValidatorJSON | undefined): string {
  const record = asRecord(validator);
  if (!record) return "unknown";
  const type = typeof record.type === "string" ? record.type : "unknown";
  if (type === "array") return `${formatValidator(record.value as ValidatorJSON)}[]`;
  if (type === "id" && typeof record.tableName === "string") return `Id<${record.tableName}>`;
  if (type === "literal") return JSON.stringify(record.value);
  if (type === "union") {
    const value = Array.isArray(record.value) ? record.value : [];
    return value.map((entry) => formatValidator(entry as ValidatorJSON)).join(" | ");
  }
  return type;
}

function placeholderForValidator(validator: ValidatorJSON | undefined): unknown {
  const record = asRecord(validator);
  if (!record) return null;
  switch (record.type) {
    case "string":
      return "";
    case "number":
    case "float64":
      return 0;
    case "int64":
      return "0";
    case "boolean":
      return false;
    case "null":
      return null;
    case "bytes":
      return "";
    case "id":
      return typeof record.tableName === "string" ? `${record.tableName}|...` : "";
    case "array":
      return [];
    case "object": {
      const fields = asRecord(record.value);
      if (!fields) return {};
      return Object.fromEntries(
        Object.entries(fields).flatMap(([name, field]) => {
          const fieldRecord = asRecord(field);
          if (fieldRecord?.optional === true) return [];
          return [[name, placeholderForValidator(fieldRecord?.fieldType as ValidatorJSON)]];
        }),
      );
    }
    case "literal":
      return record.value;
    default:
      return null;
  }
}
