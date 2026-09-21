import { Value } from "./value";
import type { GenericDataModel } from "convex/server";
import type { GenericId, ValidatorJSON } from "convex/values";
import type { MergeEffectPage, ScheduledJob, TableDef, WriteBatch } from "../storage/types";
import { errorMessage } from "../lib/error";
import { Frame } from "../merge/frame";
import { hex } from "../merge/identity";
import { Writer } from "./database";
import { Staged } from "./transaction";
import { known } from "./doc";
import { STORAGE_TABLES } from "./file";
import { Change } from "./change";
import type { Core } from "./core";
import type { Watch } from "./watch";
import { fullStore, type ServiceStore } from "./service";
import { SYSTEM_MODULES, Runnable } from "./registry";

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

/** Whether the merge effect page behind the tail and local counts was read in full. */
export type RunnerDevtoolsMergeEffectRead =
  | { status: "complete" }
  | { status: "truncated" }
  | { status: "unavailable"; error: string };

export interface RunnerDevtoolsMergeField {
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
  effectRead: RunnerDevtoolsMergeEffectRead;
  tail: number;
  tailBytes: number;
  pending: number;
  rejected: number;
  /** The held effects the page observed, in local order: what this replica's log looks like. */
  effects: RunnerDevtoolsMergeEffect[];
}

export interface RunnerDevtoolsMergeEffect {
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
  files: Record<string, unknown>[];
  idMappings: Record<string, unknown>[];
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
}

export interface RunnerDevtoolsSnapshot {
  merge: RunnerDevtoolsMergeField[];
  data: RunnerDevtoolsTable[];
  functions: RunnerDevtoolsFunction[];
  runtime: RunnerDevtoolsRuntime;
  scheduler: RunnerDevtoolsScheduler;
  schema: RunnerDevtoolsSchemaTable[];
  storage: RunnerDevtoolsStorage;
}

/** What a runtime answers devtools with; the browser port relays these across the worker. */
export interface RunnerDevtools {
  snapshot(): Promise<RunnerDevtoolsSnapshot>;
  counts(tables: string[]): Promise<Record<string, number>>;
  rows(table: string, cursor?: string | null, limit?: number): Promise<RunnerDevtoolsRows>;
  patch(table: string, id: string, fields: Record<string, unknown>): Promise<void>;
  remove(table: string, id: string): Promise<void>;
  clear(): Promise<void>;
}

export class Devtools implements RunnerDevtools {
  private readonly appTables: TableDef[];

  constructor(
    private readonly core: Core,
    private readonly watch: Pick<Watch, "invalidate">,
  ) {
    this.appTables = [...core.scope.schema.values()];
  }

  snapshot(): Promise<RunnerDevtoolsSnapshot> {
    return this.inspect("snapshot", () => this.read());
  }

  counts(tables: string[]): Promise<Record<string, number>> {
    return this.inspect("tableCounts", async () => {
      const { schema } = this.core.scope;
      const names = [...new Set(tables)].filter((table) => schema.has(table));
      return Object.fromEntries(
        await Promise.all(names.map(async (table) => [table, await this.count(table)] as const)),
      );
    });
  }

  rows(table: string, cursor: string | null = null, limit?: number): Promise<RunnerDevtoolsRows> {
    return this.inspect("listRows", async () => {
      const pageSize = clampPageSize(limit);
      if (this.core.scope.schema.has(table)) {
        const page = await this.core.store.doc.page.read({
          cursor: cursor ?? undefined,
          order: "asc",
          pageSize,
          table,
        });
        return {
          cursor: page.cursor,
          isDone: page.cursor === null,
          rows: page.docs.map((doc) => Value.object(doc)),
          table,
        };
      }
      const rows =
        table === "_scheduled_jobs"
          ? ((await fullStore(this.core.store).schedule?.read()) ?? []).map((job) =>
              Value.object(job),
            )
          : table === "_storage"
            ? (await this.storage()).files
            : table === "_id_mappings"
              ? (await this.storage()).idMappings
              : table === "_pending_uploads"
                ? (await this.storage()).uploads
                : undefined;
      if (!rows) throw new Error(`unknown table: ${table}`);
      return pageRows(table, rows, cursor, pageSize);
    });
  }

  patch(table: string, id: string, fields: Record<string, unknown>): Promise<void> {
    return this.write("patchDocument", async () => {
      if (!this.core.scope.schema.has(table)) {
        throw new Error(`devtools patch only supports app table rows: ${table}`);
      }
      if ("_id" in fields || "_creationTime" in fields) {
        throw new Error("devtools patch cannot change system fields.");
      }
      const staged = new Staged();
      await this.writer(table, staged).patch(table, rowId(table, id), Value.object(fields));
      await this.commit(table, staged.batch());
    });
  }

  remove(table: string, id: string): Promise<void> {
    return this.write("deleteDocument", async () => {
      if (!this.core.scope.schema.has(table)) {
        throw new Error(`devtools delete only supports app table rows: ${table}`);
      }
      await this.deleteDocument(table, id);
    });
  }

  clear(): Promise<void> {
    return this.write("clearData", async () => {
      const { core, watch } = this;
      const service = fullStore(core.store);
      if (!service.clear) {
        throw new Error("Convex embedded runtime storage backend does not support clearing data.");
      }
      const clear = service.clear.bind(service);
      await core.trace.span(
        "store.commit",
        {
          source: "local",
          tables: [
            ...core.schema.tables.map((table) => table.name),
            ...STORAGE_TABLES,
            "_scheduled_jobs",
          ],
        },
        clear,
      );
      watch.invalidate(Change.wholesale(core.tables));
    });
  }

  /** A setup action's `ctx.ledger.delete`: one committed row removal outside any mutation. */
  async deleteDocument(table: string, id: string): Promise<void> {
    if (!this.core.scope.schema.has(table)) {
      throw new Error(`document delete only supports app table rows: ${table}`);
    }
    const staged = new Staged();
    const root = this.writer(table, staged);
    if ((await root.get(table, rowId(table, id))) === null) return;
    await root.delete(table, rowId(table, id));
    await this.commit(table, staged.batch());
  }

  private inspect<T>(request: string, run: () => Promise<T>): Promise<T> {
    return this.core.trace.span("runtime.devtools", { request }, run);
  }

  private write<T>(request: string, run: () => Promise<T>): Promise<T> {
    return this.core.queue(() => this.inspect(request, run));
  }

  private writer(table: string, staged: Staged): Writer<GenericDataModel> {
    const { schema } = this.core.scope;
    return new Writer<GenericDataModel>(
      this.core.store,
      schema,
      this.core.ids,
      staged,
      undefined,
      schema.get(table)?.placement === "device" ? "device" : "replicated",
    );
  }

  private async commit(table: string, batch: WriteBatch): Promise<void> {
    const { core } = this;
    const commit = await core.trace.commit(
      { writes: batch.docWrites.length, deletes: batch.deletes.length },
      () =>
        core.store.commit(
          batch,
          core.scope.schema.get(table)?.placement === "device"
            ? { changes: "omit", source: "device" }
            : { changes: "omit", mutation: "none", source: "local" },
        ),
    );
    this.watch.invalidate(Change.wholesale(commit.changedTables));
  }

  private async read(): Promise<RunnerDevtoolsSnapshot> {
    const { core, appTables } = this;
    const service = fullStore(core.store);
    const [data, storage, jobs, functions, merge] = await Promise.all([
      Promise.all(
        appTables.map(async (table) => ({
          name: table.name,
          rowCount: await this.count(table.name),
          system: false,
        })),
      ),
      this.storage(),
      service.schedule?.read() ?? Promise.resolve([]),
      this.functions(),
      this.merge(),
    ]);
    return {
      merge,
      data,
      functions,
      runtime: { role: "runtime", tableCount: appTables.length },
      scheduler: { jobs },
      schema: appTables.map((table) => ({
        indexes: table.indexes.map((index) => ({ fields: [...index.fields], name: index.name })),
        name: table.name,
      })),
      storage,
    };
  }

  private async functions(): Promise<RunnerDevtoolsFunction[]> {
    const { registry, scope } = this.core;
    const entries = await Promise.all(
      Object.keys(scope.modules).flatMap((moduleId) => {
        if (SYSTEM_MODULES.has(moduleId)) return [];
        return [
          (async () => {
            const module = await registry.module(scope, moduleId);
            return Object.entries(module).flatMap(([name, value]) => {
              const fn = Runnable.decode(value);
              if (!fn) return [];
              return [
                {
                  args: functionArgs(fn),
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

  private async count(table: string): Promise<number> {
    const { store } = this.core;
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

  private async storage(): Promise<RunnerDevtoolsStorage> {
    const service = fullStore(this.core.store);
    const idMappings: Record<string, unknown>[] = [];
    const mapped = this.appTables
      .filter((def) => def.placement === "replicated")
      .map((def) => def.name);
    for (const table of [...mapped, "_storage"]) {
      for (const mapping of await service.id.page.read(table)) {
        idMappings.push(Value.object(mapping));
      }
    }
    const uploads = service.upload
      ? (await service.upload.read()).map((upload) => Value.object(upload))
      : [];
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
        if (metadata) files.push(Value.object(metadata));
      }
    }
    return { files, idMappings, uploads };
  }

  private async merge(): Promise<RunnerDevtoolsMergeField[]> {
    const service = fullStore(this.core.store);
    const fields: RunnerDevtoolsMergeField[] = [];
    for (const table of this.appTables) {
      const declared = table.mergeFields ?? [];
      if (!declared.length || table.placement !== "replicated") continue;
      for (const mapping of await service.id.page.read(table.name)) {
        const rowId = mapping.localId;
        for (const declaration of declared) {
          const at = { table: table.name, rowId, field: declaration.field };
          const manifest = await service.merge.manifest.read(at);
          if (!manifest) continue;
          const checkpoint = await service.merge.checkpoint
            .read(at, manifest.epoch)
            .catch(() => undefined);
          const counts = await mergeEffectCounts(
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
}

function functionArgs(fn: Runnable): RunnerDevtoolsFunctionArg[] {
  if (fn.argsJson?.type !== "object") return [];
  return Object.entries(fn.argsJson.value).map(([name, field]) => ({
    name,
    optional: field.optional,
    placeholder: placeholderForValidator(field.fieldType),
    type: formatValidator(field.fieldType),
  }));
}

const DEVTOOLS_MERGE_EFFECT_PAGE = 256;

/** @internal */
export async function mergeEffectCounts(
  service: ServiceStore,
  table: string,
  rowId: string,
  field: string,
  epoch: number,
  throughCursor: string | undefined,
): Promise<
  Pick<
    RunnerDevtoolsMergeField,
    "effectRead" | "effects" | "pending" | "rejected" | "tail" | "tailBytes"
  >
> {
  let page: MergeEffectPage;
  try {
    page = await service.merge.effect.page.read({
      epoch,
      field,
      limit: DEVTOOLS_MERGE_EFFECT_PAGE,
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

function devtoolsGroup(bytes: Uint8Array | ArrayBuffer): Pick<RunnerDevtoolsMergeEffect, "group"> {
  try {
    const decoded = Frame.decode(bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes));
    return {
      group: {
        id: decoded.group.id,
        context: decoded.context.leaves.map((leaf) => ({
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

function formatValidator(validator: ValidatorJSON): string {
  switch (validator.type) {
    case "array":
      return `${formatValidator(validator.value)}[]`;
    case "id":
      return `Id<${validator.tableName}>`;
    case "literal":
      return JSON.stringify(validator.value);
    case "union":
      return validator.value.map(formatValidator).join(" | ");
    default:
      return validator.type;
  }
}

function placeholderForValidator(validator: ValidatorJSON): unknown {
  switch (validator.type) {
    case "string":
    case "bytes":
      return "";
    case "number":
      return 0;
    case "bigint":
      return "0";
    case "boolean":
      return false;
    case "id":
      return `${validator.tableName}|...`;
    case "array":
      return [];
    case "object":
      return Object.fromEntries(
        Object.entries(validator.value)
          .filter(([, field]) => !field.optional)
          .map(([name, field]) => [name, placeholderForValidator(field.fieldType)]),
      );
    case "literal":
      return validator.value;
    default:
      return null;
  }
}

function rowId(table: string, id: string): GenericId<string> {
  const rowId = known(table, id);
  if (rowId === null) throw new Error(`id does not belong to table ${table}: ${id}`);
  return rowId;
}
