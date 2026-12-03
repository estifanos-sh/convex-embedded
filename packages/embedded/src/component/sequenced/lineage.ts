import { type Infer, v, type Value } from "convex/values";

import { Hasher, Hex } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { LIMITS } from "../../lib/limits";
import { Minted } from "../../lib/minted";
import { Pointer } from "../../lib/pointer";
import type { Kind } from "../../sequence/schema";
import type { Doc, QueryCtx } from "../server";
import type { Cut } from "./cut";
import type {
  Filed,
  Rendered,
  Row,
  Shared,
  Unhosted,
} from "../../../../../docs/spec/fields/lineage.yaml";
import type { Calls } from "../../../../../docs/spec/mutations/replay.yaml";
import type { Named as NamedLaw } from "../../../../../docs/spec/storage/ids.md";

/**
 * Rows' lineage ({@link Row}) and the fields they name: a
 * row a replica inserted offline is named by the id that replica minted for it, every other row
 * by its hosted id, and a collaborative field by its `fieldRef`, the lineage key of its table,
 * its row's lineage id and its name, which never changes for the field's life. Each insert of a
 * replica-minted id files its row in its `mints` page, and its lineage where a collaborative value
 * may name it ({@link Filed}), and binds the id's prefix to the root of the replica that minted
 * it, which a reclaim's fresh replica keeps, so the records it moves still insert there.
 */
export class Lineage {
  /** The documents `hosted` reads for a minted id at most: its page, within one range of a run. */
  static readonly DOCS = 1;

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

  /** {@link Unhosted} */
  async unhosted(
    rendered: unknown,
    heads: readonly Placed[],
    rows: readonly { table: string; id: string }[],
  ): Promise<Map<string, string>> {
    const known = new Map<string, string>();
    for (const { path, table, id } of heads) {
      const held = Lineage.at(rendered, path);
      if (held === id || (typeof held === "string" && Minted.owner(held) === table))
        known.set(`${table}\u0000${id}`, held);
    }
    const looked = [
      ...new Map(
        rows
          .filter(({ table, id }) => !known.has(`${table}\u0000${id}`))
          .map((row) => [`${row.table}\u0000${row.id}`, row]),
      ).values(),
    ];
    const found = await this.of(looked);
    looked.forEach(({ table, id }, at) => known.set(`${table}\u0000${id}`, found[at] ?? id));
    return known;
  }

  /**
   * Whether a value its row stores holds each id at the position its rendering does: a set's
   * members render in lineage order, which a hosted write's order need not be.
   */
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

  /** {@link Calls}; a string elsewhere that `hosted` names only costs a stamp. */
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

  /** Writes into `value` itself, so a caller hands it a copy it owns. */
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

  /**
   * The hosted id each lineage id of `rows` names, or `null` for one no replay has inserted yet.
   * Each insert of a minted id files its row in the `mints` page of its counter, so that page alone
   * answers for it, found or not, and the pages are read as {@link spans} reads them: a value naming
   * a thousand rows reads a page per 32 counters, in one index range a run of pages. `held`, ids the
   * caller already knows, only joins runs.
   */
  async hosted(
    rows: readonly { table: string; lineage: string }[],
    held: readonly { table: string; lineage: string }[] = [],
  ): Promise<(string | null)[]> {
    const found = new Map<string, string>();
    await Promise.all(
      Lineage.spans(rows, held).map(async ({ table, prefix, first, last }) => {
        for (const page of await this.db
          .query("mints")
          .withIndex("by_table_and_prefix_and_page", (q) =>
            q.eq("table", table).eq("prefix", prefix).gte("page", first).lte("page", last),
          )
          .collect())
          for (const { counter, rowId } of page.rows)
            found.set(`${table}\u0000${prefix}\u0000${counter}`, rowId);
      }),
    );
    return rows.map(({ table, lineage }) => {
      const parts = Lineage.minted(lineage);
      return parts === undefined
        ? null
        : (found.get(`${table}\u0000${parts.prefix}\u0000${parts.counter}`) ?? null);
    });
  }

  /**
   * {@link Shared}: the index ranges a lookup of `rows` reads, one for each run of consecutive
   * `mints` pages `rows` and `held` reach under one prefix, from the first page a row of `rows`
   * reaches to the last, and none for a run only `held` reaches. A page only `held` reaches within a
   * run is read again, so ids a call found before never split a record's run, as the device's meter
   * counts a range for each run its record's ids reach.
   */
  static spans(
    this: void,
    rows: readonly { table: string; lineage: string }[],
    held: readonly { table: string; lineage: string }[] = [],
  ): Span[] {
    const prefixes = new Map<
      string,
      { table: string; prefix: string; pages: Map<number, boolean> }
    >();
    const reach = (listed: readonly { table: string; lineage: string }[], asked: boolean) => {
      for (const { table, lineage } of listed) {
        const parts = Lineage.minted(lineage);
        if (parts === undefined) continue;
        const key = `${table}\u0000${parts.prefix}`;
        const entry = prefixes.get(key) ?? { table, prefix: parts.prefix, pages: new Map() };
        const page = Math.floor(parts.counter / LIMITS.mintPage);
        entry.pages.set(page, asked || entry.pages.get(page) === true);
        prefixes.set(key, entry);
      }
    };
    reach(held, false);
    reach(rows, true);
    return [...prefixes.values()].flatMap(({ table, prefix, pages }) =>
      Lineage.runs([...pages.keys()], (page) => pages.get(page) === true).map((run) => ({
        table,
        prefix,
        ...run,
      })),
    );
  }

  /**
   * The runs of consecutive pages of `pages`, each from the first page `read` keeps to the last,
   * and none for a run it keeps none of.
   */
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

  /** {@link Rendered}: the values `cuts` place, where a lineage id can sit; a text or presence cut places none. */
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

  /** The minted ids `values` hold anywhere, each with the table that minted it. */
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

  /**
   * The pairs of the minted ids `values` hold anywhere, each a lineage some replay inserted
   * ({@link NamedLaw}): the deployment's walk keeps those its field's validator types `v.id`.
   */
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

/** A run of one prefix's consecutive `mints` pages a lookup reads in one index range. */
export interface Span {
  table: string;
  prefix: string;
  first: number;
  last: number;
}

/** A pair a feed answer or an opened snapshot names: a hosted id and its row's minted lineage. */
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
