import { Cursor } from "../lib/cursor";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import { Value } from "./value";
import { Writer } from "../lib/writer";
import type { Stand } from "../storage/call";
import type { IdMapping } from "../storage/types";
import type { Answers } from "./answers";
import { Change } from "./change";
import { column } from "./doc";
import type { Core } from "./core";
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
    private readonly answers: Answers,
  ) {}

  read(table: string, cursor: string | null): Promise<RowPage> {
    return this.core.trace.span("runtime.rows", { table }, async () => {
      const scope = Cursor.scope("devtools", table);
      const after = Cursor.read(cursor, scope)?.key;
      const { schemas } = await this.core.layout;
      const page: Listed<Record<string, unknown>> = schemas.has(table)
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
  async write(
    table: string,
    id: string,
    fields: Record<string, unknown>,
    stand: Stand,
  ): Promise<void> {
    const device = await this.device(table);
    await this.edit(device ? "$devtools:replaceDevice" : "$devtools:replace", stand, {
      table,
      id,
      fields: Value.object(fields),
    });
  }

  async delete(table: string, id: string, stand: Stand): Promise<void> {
    const device = await this.device(table);
    await this.edit(device ? "$devtools:removeDevice" : "$devtools:remove", stand, { table, id });
  }

  async clear(): Promise<void> {
    const { core, watch } = this;
    const clear = core.store.clear.bind(core.store);
    const layout = await core.layout;
    const tables = [...layout.schema.tables.map((table) => table.name), ...SYSTEM_TABLES];
    await core.trace.span("store.commit", { source: "local", tables }, clear);
    watch.invalidate(Change.wholesale(layout.tables));
  }

  /** Whether `table` is an application table only the device holds; any other may not be written. */
  private async device(table: string): Promise<boolean> {
    const def = (await this.core.layout).schemas.get(table);
    if (def === undefined)
      throw new EmbeddedInvalidArgumentError(`devtools may only write app table rows: ${table}`);
    return def.placement === "device";
  }

  /** One of the runtime's own mutations, which the core runs as it runs the application's. */
  private async edit(name: string, stand: Stand, args: Record<string, unknown>): Promise<void> {
    const answer = await this.core.store.calls.call({
      kind: "mutation",
      name,
      args: Writer.encode((out) => out.value(args)),
      stand,
      internal: true,
    });
    await this.answers.value(answer);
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
    const tables = [...(await this.core.layout).replicated, "_storage"];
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
