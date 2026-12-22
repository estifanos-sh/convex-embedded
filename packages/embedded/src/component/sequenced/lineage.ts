import { Rows } from "../../lib/rows";
import { Cells } from "../../lib/cells";
import { type Infer, v, type Value } from "convex/values";

import { Hasher, Hex } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { LIMITS } from "../../lib/limits";
import { Minted } from "../../lib/minted";
import { Pointer } from "../../lib/pointer";
import { Writer } from "../../lib/writer";
import type { Kind } from "../../sequence/schema";
import type { Doc, QueryCtx } from "../server";
import type { Cut } from "./cut";
import type {
  Filed,
  Rendered,
  Row,
  Shared,
  Unhosted,
  FieldRef,
  Lookup,
} from "../../../../../docs/spec/fields/lineage.yaml";
import type { Calls } from "../../../../../docs/spec/mutations/replay.yaml";
import type { Named as NamedLaw } from "../../../../../docs/spec/storage/ids.md";

/** {@link Row} {@link Filed} */
export class Lineage {
  static readonly DOCS = 1;

  constructor(protected readonly db: QueryCtx["db"]) {}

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

  /** {@link FieldRef} */
  static ref(this: void, table: string, lineage: string, field: string): string {
    const parts = [table, lineage, field].map((part) => Writer.utf8(part));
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

  async of(rows: readonly { table: string; id: string }[]): Promise<string[]> {
    return await Promise.all(
      rows.map(async ({ table, id }) => (await this.#inserted(table, id))?.lineage ?? id),
    );
  }

  /** {@link Unhosted} */
  async unhosted(
    rendered: unknown,
    heads: readonly Placed[],
    rows: readonly { table: string; id: string }[],
  ): Promise<Rows<string>> {
    const known = new Rows<string>();
    for (const { path, table, id } of heads) {
      const held = Lineage.at(rendered, path);
      if (held === id || (typeof held === "string" && Minted.owner(held) === table))
        known.set(table, id, held);
    }
    const unknown = new Rows<{ table: string; id: string }>();
    for (const row of rows) if (!known.has(row.table, row.id)) unknown.set(row.table, row.id, row);
    const looked = [...unknown.entries()].map(([, , row]) => row);
    const found = await this.of(looked);
    looked.forEach(({ table, id }, at) => known.set(table, id, found[at] ?? id));
    return known;
  }

  /** {@link Rendered} */
  static aligned(this: void, kind: Kind): boolean {
    switch (kind.kind) {
      case "set":
        return false;
      case "list":
      case "tree":
        return Lineage.aligned(kind.item);
      case "map":
        return kind.fields.every(([, field]) => Lineage.aligned(field));
      default:
        return true;
    }
  }

  static at(this: void, value: unknown, path: string): unknown {
    return new Pointer(`/${path}`).read({ "": value });
  }

  static placed(this: void, value: unknown, placed: readonly Positions[]): Placed[] {
    return placed.flatMap(({ path, table, from, count }) =>
      (count === undefined
        ? [path]
        : Array.from({ length: count }, (_, at) => `${path}/${(from ?? 0) + at}`)
      ).flatMap((at) => {
        const id = Lineage.at(value, at);
        return typeof id === "string" ? [{ path: at, table, id }] : [];
      }),
    );
  }

  /** {@link Calls} */
  static hosting(
    this: void,
    value: Value | undefined,
    hosted: ReadonlyMap<string, string>,
  ): Value | undefined {
    if (hosted.size === 0 || value === undefined) return value;
    const visit = (held: Value): Value => {
      if (typeof held === "string") return hosted.get(held) ?? held;
      if (Array.isArray(held)) return held.map(visit);
      if (held === null || typeof held !== "object" || held instanceof ArrayBuffer) return held;
      return Object.fromEntries(Object.entries(held).map(([key, item]) => [key, visit(item)]));
    };
    return visit(value);
  }

  static rewrite(
    this: void,
    value: Value | undefined,
    placed: readonly Placed[],
    lineage: (table: string, id: string) => string,
  ): Value | undefined {
    const root: { "": Value | undefined } = { "": value };
    for (const { path, table, id } of placed) {
      const next = lineage(table, id);
      if (next !== id) new Pointer(`/${path}`).write(root, next);
    }
    return root[""];
  }

  /** {@link Lookup} {@link Shared} */
  async hosted(
    rows: readonly { table: string; lineage: string }[],
    held: readonly { table: string; lineage: string }[] = [],
  ): Promise<(string | null)[]> {
    const found = new Cells<string>();
    await Promise.all(
      Lineage.spans(rows, held).map(async (span) => {
        const { table, prefix } = span;
        for (const page of await Lineage.pages(this.db, span))
          for (const { counter, rowId } of page.rows)
            found.set(table, prefix, String(counter), rowId);
      }),
    );
    return rows.map(({ table, lineage }) => {
      const parts = Lineage.minted(lineage);
      return parts === undefined
        ? null
        : (found.get(table, parts.prefix, String(parts.counter)) ?? null);
    });
  }

  /** {@link Lookup} */
  static async pages(this: void, db: QueryCtx["db"], span: Span): Promise<Doc<"mints">[]> {
    return await db
      .query("mints")
      .withIndex("by_table_and_prefix_and_page", (q) =>
        q
          .eq("table", span.table)
          .eq("prefix", span.prefix)
          .gte("page", span.first)
          .lte("page", span.last),
      )
      .collect();
  }

  /** {@link Shared} */
  static spans(
    this: void,
    rows: readonly { table: string; lineage: string }[],
    held: readonly { table: string; lineage: string }[] = [],
  ): Span[] {
    const prefixes = new Rows<Map<number, boolean>>();
    const reach = (listed: readonly { table: string; lineage: string }[], asked: boolean) => {
      for (const { table, lineage } of listed) {
        const parts = Lineage.minted(lineage);
        if (parts === undefined) continue;
        const pages = prefixes.get(table, parts.prefix) ?? new Map<number, boolean>();
        const page = Math.floor(parts.counter / LIMITS.mintPage);
        pages.set(page, asked || pages.get(page) === true);
        prefixes.set(table, parts.prefix, pages);
      }
    };
    reach(held, false);
    reach(rows, true);
    return [...prefixes.entries()].flatMap(([table, prefix, pages]) =>
      Lineage.runs([...pages.keys()], (page) => pages.get(page) === true).map((run) => ({
        table,
        prefix,
        ...run,
      })),
    );
  }

  protected static runs(
    this: void,
    pages: readonly number[],
    read: (page: number) => boolean,
  ): { first: number; last: number }[] {
    const runs: { first: number; last: number }[] = [];
    let first: number | undefined;
    let last = 0;
    let previous: number | undefined;
    for (const page of [...pages].sort((a, b) => a - b)) {
      if (previous !== undefined && page !== previous + 1 && first !== undefined) {
        runs.push({ first, last });
        first = undefined;
      }
      previous = page;
      if (!read(page)) continue;
      first ??= page;
      last = page;
    }
    if (first !== undefined) runs.push({ first, last });
    return runs;
  }

  /** {@link Rendered} */
  static values(this: void, cuts: readonly Cut[]): unknown[] {
    return cuts.flatMap((cut) => {
      switch (cut.kind) {
        case "text":
        case "presence":
          return [];
        case "member":
          return [cut.member];
        case "splice":
          return cut.placed;
        default:
          return cut.value === undefined ? [] : [cut.value];
      }
    });
  }

  static minting(
    this: void,
    values: readonly unknown[],
  ): Map<string, { table: string; lineage: string }> {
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
    return rows;
  }

  /** {@link NamedLaw} */
  async pairs(values: readonly unknown[]): Promise<Named[]> {
    const rows = Lineage.minting(values);
    if (rows.size === 0) return [];
    const listed = [...rows.values()];
    const hosted = await this.hosted(listed);
    return listed.flatMap(({ table, lineage }, at) => {
      const id = hosted[at];
      return typeof id === "string" ? [{ table, id, lineage }] : [];
    });
  }
}

export interface Span {
  table: string;
  prefix: string;
  first: number;
  last: number;
}

export const namedValidator = () =>
  v.object({ table: v.string(), id: v.string(), lineage: v.string() });
export type Named = Infer<ReturnType<typeof namedValidator>>;

export const positionsValidator = () =>
  v.object({
    path: v.string(),
    table: v.string(),
    from: v.optional(v.number()),
    count: v.optional(v.number()),
  });
export type Positions = Infer<ReturnType<typeof positionsValidator>>;

export interface Placed {
  readonly path: string;
  readonly table: string;
  readonly id: string;
}
