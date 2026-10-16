import { Cursor } from "../lib/cursor";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import { Value } from "./value";
import type { GenericDataModel } from "convex/server";
import type { Value as ConvexValue } from "convex/values";
import type { IdMapping, WriteBatch } from "../storage/types";
import { Change } from "./change";
import { Creation } from "./creation";
import { column } from "./doc";
import type { Core } from "./core";
import { Writer } from "./database";
import { Staged } from "./transaction";
import { STORAGE_TABLES } from "./file";
import type { Watch } from "./watch";

/** One page of a listing: its rows, and the key past its last one when more follow. */
interface Listed<Row extends object = object> {
  next: readonly unknown[] | undefined;
  rows: Row[];
}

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
      const scope = Cursor.scope("devtools", table);
      const after = Cursor.read(cursor, scope)?.key;
      const page: Listed<Record<string, unknown>> = this.core.scope.schema.has(table)
        ? await this.table(table, after)
        : await this.system(table, after).then(({ next, rows }) => ({
            next,
            rows: rows.map((row) => Value.object(row)),
          }));
      return {
        cursor:
          page.next === undefined
            ? null
            : Cursor.at(
                scope,
                page.next.map((value, index) => ({ field: String(index), value })),
              ).encode(),
        rows: page.rows,
      };
    });
  }

  /** A page of an application table in its store order, past the key `after` names. */
  private async table(
    table: string,
    after: unknown[] | undefined,
  ): Promise<Listed<Record<string, unknown>>> {
    const page = await this.core.store.doc.page.read({
      ...(after === undefined ? {} : { resumeAfterKey: after.map((value) => column(value)) }),
      order: "asc",
      pageSize: PAGE,
      table,
    });
    return { next: page.next ?? undefined, rows: page.docs };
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
        new Creation(core.store.clock),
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
   * key order, past the key `after` names.
   */
  private async system(table: string, after: unknown[] | undefined): Promise<Listed> {
    const service = this.core.store;
    const [first, second] = after ?? [];
    const id = after === undefined ? undefined : Rows.text(first);
    switch (table) {
      case "_scheduled_jobs":
        return Rows.cut(
          await service.schedule.read({
            created: false,
            order: "asc",
            ...(id === undefined ? {} : { id }),
            limit: PAGE + 1,
          }),
          (job) => [job.jobId],
        );
      case "_pending_uploads":
        return Rows.cut(await service.upload.read(id ?? null, PAGE + 1), (upload) => [
          upload.localStorageId,
        ]);
      case "_id_mappings":
        return await this.mappings(
          after === undefined ? undefined : [Rows.text(first), Rows.text(second)],
        );
      case "_storage":
        return await this.files(id ?? null);
      default:
        throw new EmbeddedInvalidArgumentError(`unknown table: ${table}`);
    }
  }

  /** A cursor's text value; a cursor this listing minted holds nothing else there. */
  private static text(value: unknown): string {
    if (typeof value !== "string")
      throw new EmbeddedInvalidArgumentError("invalid pagination cursor");
    return value;
  }

  /** A page of `items` read one past it: the page, and the key of its last item when more follow. */
  private static cut<T extends object>(
    items: readonly T[],
    key: (item: T) => unknown[],
  ): { next: unknown[] | undefined; rows: T[] } {
    const rows = items.slice(0, PAGE);
    const last = rows.at(-1);
    return { next: items.length > PAGE && last !== undefined ? key(last) : undefined, rows };
  }

  /** The mappings of every table in turn, past the table and local id `mark` names. */
  private async mappings(mark: [string, string] | undefined): Promise<Listed> {
    const service = this.core.store;
    const tables = [...this.core.replicated, "_storage"];
    const start = mark === undefined ? 0 : tables.indexOf(mark[0]);
    if (start < 0) throw new EmbeddedInvalidArgumentError("invalid pagination cursor");
    const rows: IdMapping[] = [];
    for (const table of tables.slice(start)) {
      const wanted = PAGE + 1 - rows.length;
      const after = table === mark?.[0] ? mark[1] : null;
      const page = await service.id.page.read(table, after, wanted);
      rows.push(...page);
      if (rows.length > PAGE) break;
    }
    return Rows.cut(rows, (mapping) => [mapping.table, mapping.localId]);
  }

  /**
   * Files a page at a time, in id order past `after`: every file the device holds is mapped from
   * the moment it is stored, an upload still held included, each read for its metadata.
   */
  private async files(after: string | null): Promise<Listed> {
    const service = this.core.store;
    const page = Rows.cut(await service.id.page.read("_storage", after, PAGE + 1), (mapping) => [
      mapping.localId,
    ]);
    const rows: object[] = [];
    for (const { localId } of page.rows) {
      const metadata = await service.file.read(localId);
      if (metadata) rows.push(metadata);
    }
    return { next: page.next, rows };
  }
}
