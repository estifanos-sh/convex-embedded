import { EmbeddedInvalidArgumentError } from "../lib/error";
import { Value } from "./value";
import type { GenericDataModel } from "convex/server";
import type { Value as ConvexValue } from "convex/values";
import type { IdMapping, WriteBatch } from "../storage/types";
import { Change } from "./change";
import type { Core } from "./core";
import { Writer } from "./database";
import { Staged } from "./transaction";
import { STORAGE_TABLES } from "./file";
import type { Watch } from "./watch";

export interface RowPage {
  cursor: string | null;
  rows: Record<string, unknown>[];
}

export const SYSTEM_TABLES = [...STORAGE_TABLES, "_scheduled_jobs"];
const PAGE = 100;

/** Devtools' window into one store: a page of any table, one document written or erased, one wipe. */
export class Rows {
  constructor(
    private readonly core: Core,
    private readonly watch: Pick<Watch, "invalidate">,
  ) {}

  read(table: string, cursor: string | null): Promise<RowPage> {
    return this.core.trace.span("runtime.rows", { table }, async () => {
      if (this.core.scope.schema.has(table)) {
        const page = await this.core.store.doc.page.read({
          cursor: cursor ?? undefined,
          order: "asc",
          pageSize: PAGE,
          table,
        });
        return { cursor: page.cursor, rows: page.docs };
      }
      const page = await this.system(table, cursor);
      return { cursor: page.cursor, rows: page.rows.map((row) => Value.object(row)) };
    });
  }

  /** Replaces the document's fields; a field the editor dropped is gone, not kept by a merge. */
  write(
    table: string,
    id: string,
    fields: Record<string, unknown>,
    guard: () => void,
  ): Promise<void> {
    return this.commit(table, guard, async (writer) => {
      const typed = writer.normalizeId(table, id);
      if (typed === null)
        throw new EmbeddedInvalidArgumentError(`replace: id does not belong to table ${table}`);
      const doc: Record<string, ConvexValue> = {};
      for (const [key, value] of Object.entries(Value.object(fields))) {
        if (value !== undefined) Value.put(doc, key, value);
      }
      await writer.replace(table, typed, doc);
    });
  }

  delete(table: string, id: string, guard: () => void): Promise<void> {
    return this.commit(table, guard, async (writer) => {
      const typed = writer.normalizeId(table, id);
      if (typed !== null && (await writer.get(table, typed)) !== null) {
        await writer.delete(table, typed);
      }
    });
  }

  /** `guard` throws, in the store queue, when the store left the partition the caller runs in. */
  clear(guard: () => void): Promise<void> {
    const { core, watch } = this;
    return core.queue(async () => {
      guard();
      const clear = core.store.clear.bind(core.store);
      const tables = [...core.schema.tables.map((table) => table.name), ...SYSTEM_TABLES];
      await core.trace.span("store.commit", { source: "local", tables }, clear);
      watch.invalidate(Change.wholesale(core.tables));
    });
  }

  private commit(
    table: string,
    guard: () => void,
    stage: (writer: Writer<GenericDataModel>) => Promise<void>,
  ): Promise<void> {
    const { core } = this;
    const { schema } = core.scope;
    const device = schema.get(table)?.placement === "device";
    return core.queue(async () => {
      guard();
      if (!schema.has(table))
        throw new EmbeddedInvalidArgumentError(`devtools may only write app table rows: ${table}`);
      const staged = new Staged();
      const writer = new Writer<GenericDataModel>(
        core.store,
        schema,
        core.ids,
        staged,
        undefined,
        device ? "device" : "replicated",
      );
      await stage(writer);
      const batch: WriteBatch = staged.batch();
      const commit = await core.trace.commit(
        { writes: batch.docWrites.length, deletes: batch.deletes.length },
        () =>
          core.store.commit(
            batch,
            device
              ? { changes: "omit", source: "device" }
              : { changes: "omit", mutation: "none", source: "local" },
          ),
      );
      this.watch.invalidate(Change.wholesale(commit.changedTables));
    });
  }

  /**
   * A page of a system table, read through the store a page at a time: each table in its store
   * key order, past the key the cursor names.
   */
  private async system(
    table: string,
    cursor: string | null,
  ): Promise<{ cursor: string | null; rows: object[] }> {
    const service = this.core.store;
    switch (table) {
      case "_scheduled_jobs":
        return Rows.cut(
          await service.schedule.read({
            created: false,
            order: "asc",
            ...(cursor === null ? {} : { id: cursor }),
            limit: PAGE + 1,
          }),
          (job) => job.jobId,
        );
      case "_pending_uploads":
        return Rows.cut(
          await service.upload.read(cursor, PAGE + 1),
          (upload) => upload.localStorageId,
        );
      case "_id_mappings":
        return await this.mappings(cursor);
      case "_storage":
        return await this.files(cursor);
      default:
        throw new EmbeddedInvalidArgumentError(`unknown table: ${table}`);
    }
  }

  /** A page of `items` read one past it: the page, and the key of its last item when more follow. */
  private static cut<T>(
    items: readonly T[],
    key: (item: T) => string,
  ): { cursor: string | null; rows: T[] } {
    const rows = items.slice(0, PAGE);
    const last = rows.at(-1);
    return { cursor: items.length > PAGE && last !== undefined ? key(last) : null, rows };
  }

  /** The mappings of every table in turn: a cursor names a table and the local id past which. */
  private async mappings(
    cursor: string | null,
  ): Promise<{ cursor: string | null; rows: object[] }> {
    const service = this.core.store;
    const tables = [...this.core.replicated, "_storage"];
    const mark = cursor === null ? undefined : Rows.mark(cursor);
    const start = mark === undefined ? 0 : tables.indexOf(mark[0]);
    if (cursor !== null && (mark === undefined || start < 0))
      throw new EmbeddedInvalidArgumentError(`invalid pagination cursor: ${cursor}`);
    const rows: IdMapping[] = [];
    for (const table of tables.slice(start)) {
      const wanted = PAGE + 1 - rows.length;
      const after = table === mark?.[0] ? mark[1] : null;
      const page = await service.id.page.read(table, after, wanted);
      rows.push(...page);
      if (rows.length > PAGE) break;
    }
    return Rows.cut(rows, (mapping) => JSON.stringify([mapping.table, mapping.localId]));
  }

  /** The table and local id a mappings cursor names, or `undefined` for any other text. */
  private static mark(cursor: string): [string, string] | undefined {
    let parsed: unknown;
    try {
      parsed = JSON.parse(cursor);
    } catch {
      return undefined;
    }
    if (!Array.isArray(parsed)) return undefined;
    const [table, after] = parsed;
    return typeof table === "string" && typeof after === "string" ? [table, after] : undefined;
  }

  /**
   * Files a page at a time, in id order past the cursor: every file the device holds is mapped
   * from the moment it is stored, an upload still held included, each read for its metadata.
   */
  private async files(cursor: string | null): Promise<{ cursor: string | null; rows: object[] }> {
    const service = this.core.store;
    const page = Rows.cut(
      await service.id.page.read("_storage", cursor, PAGE + 1),
      (mapping) => mapping.localId,
    );
    const rows: object[] = [];
    for (const { localId } of page.rows) {
      const metadata = await service.file.read(localId);
      if (metadata) rows.push(metadata);
    }
    return { cursor: page.cursor, rows };
  }
}
