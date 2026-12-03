import { hostedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Doc, Id, MutationCtx } from "../server";
import { Lineage } from "./lineage";
import { Taken } from "./taken";
import type { Filed } from "../../../../../docs/spec/fields/lineage.yaml";

/** The rows a record files in one `mints` page. */
interface Page {
  table: string;
  prefix: string;
  page: number;
  entries: { counter: number; rowId: string }[];
}

const claimRefused = (message: string) => hostedError("EMBEDDED_INVALID_ARGUMENT", message);

/** A `mints` page as a settle holds it: its row, `null` while none is filed. */
interface Held {
  id: Id<"mints"> | null;
  rows: Doc<"mints">["rows"];
}

/**
 * Row lineage as a replay's inserts write it, one a settle: each prefix's minter and each `mints`
 * page is read once a settle, however many of its records insert under it, and a record's pages
 * of one prefix in one index range for each run of consecutive pages.
 */
export class Insertions extends Lineage {
  readonly #minters = new Map<string, Promise<string | null>>();
  readonly #pages = new Map<string, Held>();

  constructor(protected override readonly db: MutationCtx["db"]) {
    super(db);
  }

  /**
   * File the rows a record's replay inserted, each under the id its replica minted: `minted`, the
   * record's inserts as its envelope joins them, and `taken`, the hosted id each took by its place
   * (`Taken`), an insert the run made no row for empty. Each id must be one minted for a table
   * and name no other row. Each `(table, prefix, counter)` names one row, and each prefix belongs
   * to `owner`, the root of the replica that first inserted under it. A lineage id is its table,
   * prefix and counter, so the `mints` page of its counter alone says whether a row holds it; a
   * row the replay inserted is new to this transaction, so no filing names it yet. Each page and
   * prefix the rows share is read and written once. Only a row of `filed`, a table a
   * collaborative value may name, files its `insertions` row ({@link Filed}).
   */
  async insert(
    minted: string,
    taken: string,
    filed: ReadonlySet<string>,
    counter: number,
    owner: string,
  ): Promise<void> {
    const pages = new Map<string, Page>();
    const randoms = new Set<string>();
    const ids = Taken.decode(taken);
    const rows: { table: string; id: string; ordinal: number; lineage: string }[] = [];
    // A record's ids run on under one prefix, page after page: each is keyed once, not once an id.
    let random: string | undefined;
    let last: Page | undefined;
    for (const [ordinal, lineage] of (minted.length === 0 ? [] : minted.split(",")).entries()) {
      const id = ids[ordinal];
      if (id === undefined || id === null || lineage.length === 0) continue;
      const parts = Insertions.minted(lineage);
      if (parts === undefined)
        throw claimRefused(`A replay's insert claims ${lineage}, no id minted for it.`);
      if (filed.has(parts.table)) rows.push({ table: parts.table, id, ordinal, lineage });
      if (parts.random !== random) {
        random = parts.random;
        randoms.add(random);
      }
      const page = Math.floor(parts.counter / LIMITS.mintPage);
      if (last?.page !== page || last.prefix !== parts.prefix) {
        const key = `${parts.table}\u0000${parts.prefix}\u0000${page}`;
        last = pages.get(key) ?? { table: parts.table, prefix: parts.prefix, page, entries: [] };
        pages.set(key, last);
      }
      last.entries.push({ counter: parts.counter, rowId: id });
    }
    await Promise.all([
      ...[...randoms].map(async (random) => await this.#mint(random, owner)),
      this.#read(pages.values()),
    ]);
    await Promise.all(
      [...pages].map(async ([key, { table, prefix, page, entries }]) => {
        const held = this.#pages.get(key) ?? { id: null, rows: [] };
        const taken = new Set(held.rows.map((entry) => entry.counter));
        for (const entry of entries) {
          if (taken.has(entry.counter))
            throw claimRefused(
              `A replay claims counter ${entry.counter} under ${prefix}, which names another row.`,
            );
          taken.add(entry.counter);
        }
        const rows = [...held.rows, ...entries];
        const id =
          held.id === null ? await this.db.insert("mints", { table, prefix, page, rows }) : held.id;
        if (held.id !== null) await this.db.patch("mints", id, { rows });
        this.#pages.set(key, { id, rows });
      }),
    );
    for (const { table, id, ordinal, lineage } of rows)
      await this.db.insert("insertions", { table, rowId: id, owner, counter, ordinal, lineage });
  }

  async #mint(random: string, owner: string): Promise<void> {
    const held =
      this.#minters.get(random) ??
      this.db
        .query("minters")
        .withIndex("by_prefix", (q) => q.eq("prefix", random))
        .unique()
        .then((binding) => binding?.owner ?? null);
    this.#minters.set(random, held);
    const bound = await held;
    if (bound === null) {
      this.#minters.set(random, Promise.resolve(owner));
      await this.db.insert("minters", { prefix: random, owner });
    } else if (bound !== owner)
      throw claimRefused(`A replay claims an id under ${random}, minted by another replica.`);
  }

  /**
   * Reads the `mints` pages of `pages` this settle holds none of: each run of consecutive pages of
   * one prefix in one index range, from its first page unheld to its last, so a record's thousand
   * ids under one prefix read their pages in one range, not one a page. A range read counts each
   * page it returns (convex `crates/database/src/query/index_range.rs` 35d5052382, `start_next`),
   * so a held page within a run is read again, as the device's meter counts every page a record
   * reaches.
   */
  async #read(pages: Iterable<Page>): Promise<void> {
    const prefixes = new Map<string, { table: string; prefix: string; pages: number[] }>();
    for (const { table, prefix, page } of pages) {
      const key = `${table}\u0000${prefix}`;
      const held = prefixes.get(key) ?? { table, prefix, pages: [] };
      held.pages.push(page);
      prefixes.set(key, held);
    }
    const ranges: { table: string; prefix: string; first: number; last: number }[] = [];
    for (const { table, prefix, pages } of prefixes.values()) {
      pages.sort((a, b) => a - b);
      let first: number | undefined;
      let last: number | undefined;
      let previous: number | undefined;
      for (const page of pages) {
        if (previous !== undefined && page !== previous + 1 && first !== undefined) {
          ranges.push({ table, prefix, first, last: last ?? first });
          first = undefined;
        }
        previous = page;
        if (this.#pages.has(`${table}\u0000${prefix}\u0000${page}`)) continue;
        first ??= page;
        last = page;
      }
      if (first !== undefined) ranges.push({ table, prefix, first, last: last ?? first });
    }
    await Promise.all(
      ranges.map(async ({ table, prefix, first, last }) => {
        const rows = await this.db
          .query("mints")
          .withIndex("by_table_and_prefix_and_page", (q) =>
            q.eq("table", table).eq("prefix", prefix).gte("page", first).lte("page", last),
          )
          .collect();
        for (let page = first; page <= last; page += 1)
          this.#pages.set(`${table}\u0000${prefix}\u0000${page}`, { id: null, rows: [] });
        for (const row of rows)
          this.#pages.set(`${table}\u0000${prefix}\u0000${row.page}`, {
            id: row._id,
            rows: row.rows,
          });
      }),
    );
  }
}
