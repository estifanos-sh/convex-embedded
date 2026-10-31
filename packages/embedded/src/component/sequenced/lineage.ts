import { type Infer, v } from "convex/values";

import { Hasher, Hex } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { LIMITS } from "../../lib/limits";
import { Minted } from "../../lib/minted";
import type { Doc, QueryCtx } from "../server";
import { decodeEntry } from "../../sequence/op";
import type { Row } from "../../../../../docs/spec/fields/lineage.yaml";
import type { Named as NamedLaw } from "../../../../../docs/spec/storage/ids.md";

/**
 * Rows' lineage ({@link Row}) and the fields they name: a
 * row a replica inserted offline is named by the id that replica minted for it, every other row
 * by its hosted id, and a collaborative field by its `fieldRef`, the lineage key of its table,
 * its row's lineage id and its name, which never changes for the field's life. Each insert of a
 * replica-minted id files its row, and binds the id's prefix to the root of the replica that
 * minted it, which a reclaim's fresh replica keeps, so the records it moves still insert there.
 */
export class Lineage {
  constructor(protected readonly db: QueryCtx["db"]) {}

  /**
   * A minted id's parts (`Minted`): its table, random prefix and counter, or `undefined` for text no
   * replica mints. A `mints` page files its counter as a number, so a counter past what one holds
   * exactly names no minted id.
   */
  protected static minted(this: void, lineage: string) {
    const split = Minted.split(lineage);
    if (split < 0) return undefined;
    const table = lineage.slice(0, split);
    const random = lineage.slice(split + 1, split + 17);
    const counter = Number.parseInt(lineage.slice(split + 17, split + 33), 16);
    return Number.isSafeInteger(counter)
      ? { table, random, prefix: `${table}|${random}`, counter }
      : undefined;
  }

  /** `fieldRef`: `H(field-lineage-key, 0x00 ‖ lp(lp(table) ‖ lp(lineage) ‖ lp(field)))`, in hex. */
  static ref(this: void, table: string, lineage: string, field: string): string {
    const parts = [table, lineage, field].map((part) => new TextEncoder().encode(part));
    const body = new Uint8Array(parts.reduce((sum, part) => sum + 4 + part.length, 0));
    const view = new DataView(body.buffer);
    let at = 0;
    for (const part of parts) {
      view.setUint32(at, part.length);
      body.set(part, at + 4);
      at += 4 + part.length;
    }
    return Hex.encode(
      new Hasher(Domain.FIELD_LINEAGE_KEY).fixed(Uint8Array.of(0)).bytes(body).finish(),
    );
  }

  async #inserted(table: string, rowId: string): Promise<Doc<"insertions"> | null> {
    return await this.db
      .query("insertions")
      .withIndex("by_table_and_rowid", (q) => q.eq("table", table).eq("rowId", rowId))
      .unique();
  }

  /** Each row's lineage id: the id the replica that inserted it minted, or its hosted id. */
  async of(rows: readonly { table: string; id: string }[]): Promise<string[]> {
    return await Promise.all(
      rows.map(async ({ table, id }) => (await this.#inserted(table, id))?.lineage ?? id),
    );
  }

  /**
   * The hosted id each lineage id names, or `null` for one no replay has inserted yet. Each insert
   * of a minted id files its row in the `mints` page of its counter, so that page alone answers for
   * it, found or not: a value naming a thousand rows reads a page per 32 counters, not a row each.
   */
  async hosted(rows: readonly { table: string; lineage: string }[]): Promise<(string | null)[]> {
    const found = new Map<string, string>();
    const prefixes = new Map<string, { table: string; prefix: string; pages: Set<number> }>();
    for (const { table, lineage } of rows) {
      const parts = Lineage.minted(lineage);
      if (parts === undefined) continue;
      const key = `${table}\u0000${parts.prefix}`;
      const held = prefixes.get(key) ?? { table, prefix: parts.prefix, pages: new Set<number>() };
      held.pages.add(Math.floor(parts.counter / LIMITS.mintPage));
      prefixes.set(key, held);
    }
    const file = (table: string, prefix: string, held: Doc<"mints"> | null) => {
      for (const { counter, rowId } of held?.rows ?? [])
        found.set(`${table}\u0000${prefix}\u0000${counter}`, rowId);
    };
    await Promise.all(
      [...prefixes.values()].map(async ({ table, prefix, pages }) => {
        // A prefix's pages are read as one range when they lie close together, else one by one.
        const [first, last] = [Math.min(...pages), Math.max(...pages)];
        if (last - first < 2 * pages.size + 2) {
          for (const held of await this.db
            .query("mints")
            .withIndex("by_table_and_prefix_and_page", (q) =>
              q.eq("table", table).eq("prefix", prefix).gte("page", first).lte("page", last),
            )
            .collect())
            file(table, prefix, held);
          return;
        }
        await Promise.all(
          [...pages].map(async (page) => {
            const held = await this.db
              .query("mints")
              .withIndex("by_table_and_prefix_and_page", (q) =>
                q.eq("table", table).eq("prefix", prefix).eq("page", page),
              )
              .unique();
            file(table, prefix, held);
          }),
        );
      }),
    );
    const key = ({ table, lineage }: { table: string; lineage: string }) => {
      const parts = Lineage.minted(lineage);
      return parts === undefined
        ? `${table}\u0000${lineage}`
        : `${table}\u0000${parts.prefix}\u0000${parts.counter}`;
    };
    await Promise.all(
      rows
        .filter((row) => Lineage.minted(row.lineage) === undefined && !found.has(key(row)))
        .map(async (row) => {
          const insertion = await this.db
            .query("insertions")
            .withIndex("by_table_and_lineage", (q) =>
              q.eq("table", row.table).eq("lineage", row.lineage),
            )
            .unique();
          if (insertion !== null) found.set(key(row), insertion.rowId);
        }),
    );
    return rows.map((row) => found.get(key(row)) ?? null);
  }

  /**
   * The pairs of the minted ids `values` hold anywhere, each a lineage some replay inserted
   * ({@link NamedLaw}): the deployment's walk keeps those its field's validator types `v.id`.
   */
  async pairs(values: readonly unknown[]): Promise<Named[]> {
    const rows = new Map<string, { table: string; lineage: string }>();
    const visit = (held: unknown): void => {
      if (typeof held === "string") {
        const table = Minted.owner(held);
        if (table !== undefined) rows.set(held, { table, lineage: held });
      } else if (Array.isArray(held)) for (const item of held) visit(item);
      else if (held !== null && typeof held === "object" && !(held instanceof ArrayBuffer))
        for (const item of Object.values(held)) visit(item);
    };
    for (const value of values) visit(value);
    if (rows.size === 0) return [];
    const listed = [...rows.values()];
    const hosted = await this.hosted(listed);
    return listed.flatMap(({ table, lineage }, at) => {
      const id = hosted[at];
      return typeof id === "string" ? [{ table, id, lineage }] : [];
    });
  }

  /** Whether the field `doc` heads is one of `ids`, so may hold a minted id. */
  static typed(this: void, ids: IdFields, doc: { table?: string; name?: string } | null): boolean {
    return Lineage.#of(ids, doc) !== undefined;
  }

  /** The pairs of `pairs` naming a table an id inside the field `doc` heads may name. */
  static named(
    this: void,
    ids: IdFields,
    doc: { table?: string; name?: string } | null,
    pairs: readonly Named[],
  ): Named[] {
    const tables = Lineage.#of(ids, doc)?.tables;
    return tables === undefined ? [] : pairs.filter(({ table }) => tables.includes(table));
  }

  static #of(ids: IdFields, doc: { table?: string; name?: string } | null) {
    return ids.find(({ table, field }) => table === doc?.table && field === doc.name);
  }

  /** The values an entry's ops place, assign, add or mark: every value it introduces. */
  static introduced(this: void, entry: Uint8Array): unknown[] {
    return decodeEntry(entry).resolved.flatMap(({ form }): unknown[] => {
      switch (form.kind) {
        case "mark":
          return form.op.value === undefined ? [] : [form.op.value];
        case "list":
          return form.op.kind === "place" ? form.op.items.map(([, content]) => content.value) : [];
        case "keyed":
          return "value" in form.op && typeof form.op.value !== "number" ? [form.op.value] : [];
        default:
          return [];
      }
    });
  }
}

/** A pair a feed answer or an opened snapshot names: a hosted id and its row's minted lineage. */
export const namedValidator = v.object({ table: v.string(), id: v.string(), lineage: v.string() });
export type Named = Infer<typeof namedValidator>;

/** The collaborative fields whose validator types `v.id` anywhere in them, and the tables it may name. */
export const idFieldsValidator = v.array(
  v.object({ table: v.string(), field: v.string(), tables: v.array(v.string()) }),
);
export type IdFields = Infer<typeof idFieldsValidator>;
