import { EmbeddedInvalidArgumentError, EmbeddedUnsupportedError } from "../lib/error";
import { Value } from "./value";
import type { GenericDataModel } from "convex/server";
import type { Value as ConvexValue } from "convex/values";
import type { WriteBatch } from "../storage/types";
import { Change } from "./change";
import type { Core } from "./core";
import { Writer } from "./database";
import { Staged } from "./transaction";
import { STORAGE_TABLES } from "./file";
import { fullStore } from "./service";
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
        return { cursor: page.cursor, rows: page.docs.map((doc) => Value.object(doc)) };
      }
      const rows = (await this.system(table)).map((row) => Value.object(row));
      const start = cursor === null ? 0 : Number(cursor);
      const end = start + PAGE;
      return { cursor: end < rows.length ? String(end) : null, rows: rows.slice(start, end) };
    });
  }

  /** Replaces the document's fields; a field the editor dropped is gone, not kept by a merge. */
  write(table: string, id: string, fields: Record<string, unknown>): Promise<void> {
    return this.commit(table, async (writer) => {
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

  delete(table: string, id: string): Promise<void> {
    return this.commit(table, async (writer) => {
      const typed = writer.normalizeId(table, id);
      if (typed !== null && (await writer.get(table, typed)) !== null) {
        await writer.delete(table, typed);
      }
    });
  }

  clear(): Promise<void> {
    const { core, watch } = this;
    return core.queue(async () => {
      const service = fullStore(core.store);
      if (!service.clear) {
        throw new EmbeddedUnsupportedError(
          "Convex embedded runtime storage backend does not support clearing data.",
        );
      }
      const clear = service.clear.bind(service);
      const tables = [...core.schema.tables.map((table) => table.name), ...SYSTEM_TABLES];
      await core.trace.span("store.commit", { source: "local", tables }, clear);
      watch.invalidate(Change.wholesale(core.tables));
    });
  }

  private commit(
    table: string,
    stage: (writer: Writer<GenericDataModel>) => Promise<void>,
  ): Promise<void> {
    const { core } = this;
    const { schema } = core.scope;
    const device = schema.get(table)?.placement === "device";
    return core.queue(async () => {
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

  private async system(table: string): Promise<object[]> {
    const service = fullStore(this.core.store);
    switch (table) {
      case "_scheduled_jobs":
        return (await service.schedule?.read()) ?? [];
      case "_pending_uploads":
        return (await service.upload?.read()) ?? [];
      case "_id_mappings":
        return this.mappings();
      case "_storage": {
        if (!service.file) return [];
        const ids = new Set<string>();
        for (const mapping of await service.id.page.read("_storage")) ids.add(mapping.localId);
        for (const upload of (await service.upload?.read()) ?? []) ids.add(upload.localStorageId);
        const files = [];
        for (const id of ids) {
          const metadata = await service.file.read(id);
          if (metadata) files.push(metadata);
        }
        return files;
      }
      default:
        throw new EmbeddedInvalidArgumentError(`unknown table: ${table}`);
    }
  }

  private async mappings() {
    const service = fullStore(this.core.store);
    const mapped = [];
    for (const table of [...this.core.replicated, "_storage"]) {
      mapped.push(...(await service.id.page.read(table)));
    }
    return mapped;
  }
}
