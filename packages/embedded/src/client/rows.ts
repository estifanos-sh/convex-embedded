import type { Devtools } from "../../../../docs/spec/errors/unsupported.yaml";
import type { Window } from "../../../../docs/spec/runtime/client.yaml";
import { Cursor } from "../lib/cursor";
import { EmbeddedInvalidArgumentError } from "../lib/error";
import { Value } from "./value";
import { Writer } from "../lib/writer";
import type { Stand } from "../storage/call";
import type { IdMap } from "../storage/types";
import type { Answers } from "./answers";
import { Change } from "./change";
import { column } from "./doc";
import type { Core } from "./core";
import { STORAGE_TABLES } from "./file";
import type { Watch } from "./watch";

/** {@link Window} */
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

/** {@link Window} */
export class Rows {
  constructor(
    private readonly core: Core,
    private readonly watch: Pick<Watch, "invalidate">,
    private readonly answers: Answers,
  ) {}

  read(table: string, cursor: string | null): Promise<RowPage> {
    return this.core.trace.span("runtime.rows", { table }, async () => {
      const scope = Cursor.scope("devtools", table);
      const after = Cursor.read(cursor, [scope])?.key;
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

  /** {@link Window} */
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

  /** {@link Window} {@link Devtools} */
  async write(
    table: string,
    id: string,
    fields: Record<string, unknown>,
    stand: Stand,
  ): Promise<void> {
    await this.edit("$devtools:replace", stand, { table, id, fields: Value.object(fields) });
  }

  async delete(table: string, id: string, stand: Stand): Promise<void> {
    await this.edit("$devtools:remove", stand, { table, id });
  }

  async clear(): Promise<void> {
    const { core, watch } = this;
    const clear = core.store.clear.bind(core.store);
    const layout = await core.layout;
    const tables = [...layout.schema.tables.map((table) => table.name), ...SYSTEM_TABLES];
    await core.trace.span("store.commit", { source: "local", tables }, clear);
    watch.invalidate(Change.wholesale(layout.tables));
  }

  /** {@link Window} */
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

  /** {@link Window} */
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

  /** {@link Window} */
  private static text(value: unknown): string {
    if (typeof value !== "string")
      throw new EmbeddedInvalidArgumentError("invalid pagination cursor");
    return value;
  }

  /** {@link Window} */
  private static cut<T extends object>(
    items: readonly T[],
    key: (item: T) => unknown[],
  ): { next: unknown[] | undefined; rows: T[] } {
    const rows = items.slice(0, PAGE);
    const last = rows.at(-1);
    return { next: items.length > PAGE && last !== undefined ? key(last) : undefined, rows };
  }

  /** {@link Window} */
  private async mappings(mark: [string, string] | undefined): Promise<Listed> {
    const service = this.core.store;
    const tables = [...(await this.core.layout).replicated, "_storage"];
    const start = mark === undefined ? 0 : tables.indexOf(mark[0]);
    if (start < 0) throw new EmbeddedInvalidArgumentError("invalid pagination cursor");
    const rows: IdMap[] = [];
    for (const table of tables.slice(start)) {
      const wanted = PAGE + 1 - rows.length;
      const after = table === mark?.[0] ? mark[1] : null;
      const page = await service.id.page.read(table, after, wanted);
      rows.push(...page);
      if (rows.length > PAGE) break;
    }
    return Rows.cut(rows, (mapping) => [mapping.table, mapping.localId]);
  }

  /** {@link Window} */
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
