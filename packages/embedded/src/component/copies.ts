import type { Infer, Value } from "convex/values";

import { buffer } from "../merge/identity";
import { Fields } from "./merge/field";
import { Materialize } from "./materialize";
import type { copyRequestValidator, mirrorRequestValidator, mirroredValidator } from "./model";
import type { Doc, MutationCtx, QueryCtx } from "./server";

type CopyRequest = Infer<typeof copyRequestValidator>;
type ReadRequest = Infer<typeof mirrorRequestValidator>;
type Read = Infer<typeof mirroredValidator>;
type Entry = Doc<"copies">["fields"][number];

/**
 * What a hosted read of a replicated row reads, kept beside the row's fields in the component by
 * the commit that lands each group: the row's lineage, and each collaborative field's lineage
 * key, newest commit and rendered value. A read is one point read a row.
 */
export class Copies<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** Each row's copy as `rows` asks: its sync state, and the value of each field in `render`. */
  async read(rows: readonly ReadRequest[]): Promise<Read[]> {
    return await Promise.all(
      rows.map(async ({ table, rowId, fields, render }) => {
        const held = await this.#held(table, rowId);
        const entries = new Map(held?.fields.map((entry) => [entry.field, entry]));
        const values: Record<string, Value> = {};
        for (const field of render) {
          const value = entries.get(field)?.value;
          if (value !== undefined) values[field] = value;
        }
        return {
          table,
          rowId,
          ...(held?.lineage === undefined ? {} : { lineage: held.lineage }),
          fields: fields.flatMap((field) => {
            const entry = entries.get(field);
            if (entry === undefined) return [];
            const { cursor } = entry;
            return [
              {
                field,
                lineage: entry.lineage,
                ...(typeof cursor === "bigint" ? { cursor } : {}),
              },
            ];
          }),
          values,
        };
      }),
    );
  }

  /**
   * Rewrites each row's copy: every field `render` names takes its value (read back by its write,
   * else rendered from the arena now) and its newest commit, and every other declared field keeps
   * what it held, or starts with its lineage. Answers the values it wrote.
   */
  async write(this: Copies<MutationCtx>, rows: readonly CopyRequest[]): Promise<Read[]> {
    const fields = new Fields(this.ctx);
    const unread = rows.flatMap(({ table, rowId, render, values, shapes }) => {
      const given: Record<string, unknown> = values ?? {};
      const missing = render.filter((field) => !Object.hasOwn(given, field));
      return missing.length === 0
        ? []
        : [{ table, rowId, fields: missing, ...(shapes === undefined ? {} : { shapes }) }];
    });
    const rendered = new Map(
      (await new Materialize(this.ctx).read(unread)).map((each) => [
        `${each.table}\u0000${each.rowId}`,
        each.values,
      ]),
    );
    const written: Read[] = [];
    for (const row of rows) {
      const { table, rowId } = row;
      const held = await this.#held(table, rowId);
      const entries = new Map(held?.fields.map((entry) => [entry.field, entry]));
      const given: Record<string, unknown> = row.values ?? {};
      const drawn: Record<string, unknown> = rendered.get(`${table}\u0000${rowId}`) ?? {};
      const render = new Set(row.render);
      const values: Record<string, unknown> = {};
      const next: Entry[] = [];
      for (const field of row.fields) {
        const at = { table, rowId, field };
        const prior = entries.get(field);
        const lineage = prior?.lineage ?? buffer(await fields.canonical(at));
        if (!render.has(field)) {
          next.push(prior ?? { field, lineage });
          continue;
        }
        const value = Object.hasOwn(given, field) ? given[field] : drawn[field];
        if (value !== undefined) values[field] = value;
        const cursor = await fields.head(at);
        next.push({
          field,
          lineage,
          ...(cursor === undefined ? {} : { cursor }),
          ...(value === undefined ? {} : { value }),
        });
      }
      const lineage = row.lineage ?? held?.lineage;
      const copy = { table, rowId, ...(lineage === undefined ? {} : { lineage }), fields: next };
      if (held === null) await this.ctx.db.insert("copies", copy);
      else await this.ctx.db.replace("copies", held._id, copy);
      written.push({ table, rowId, fields: [], values });
    }
    return written;
  }

  /** A row's copy; `first`, as a row has one, so the read takes that document and no other. */
  #held(table: string, rowId: string) {
    return this.ctx.db
      .query("copies")
      .withIndex("by_table_and_rowid", (q) => q.eq("table", table).eq("rowId", rowId))
      .first();
  }
}
