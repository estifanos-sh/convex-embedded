import { hostedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Doc, Id, MutationCtx } from "../server";
import { Lineage } from "./lineage";
import type { Filed } from "../../../../../docs/spec/fields/lineage.yaml";

const claimRefused = (message: string) => hostedError("EMBEDDED_INVALID_ARGUMENT", message);

/**
 * Row lineage as a replay's inserts write it, one a settle: each prefix's minter and each `mints`
 * page is read once a settle, however many of its records insert under it.
 */
export class Insertions extends Lineage {
  readonly #minters = new Map<string, Promise<string | null>>();
  readonly #pages = new Map<
    string,
    Promise<{ id: Id<"mints"> | null; rows: Doc<"mints">["rows"] }>
  >();

  constructor(protected override readonly db: MutationCtx["db"]) {
    super(db);
  }

  /**
   * File the rows a record's replay inserted, each under the id its replica minted: each id must be
   * one minted for its row's table and name no other row. Each `(table, prefix, counter)` names
   * one row, and each prefix belongs to `owner`, the root of the replica that first inserted under
   * it. A lineage id is its table, prefix and counter, so the `mints` page of its counter alone
   * says whether a row holds it; a row the replay inserted is new to this transaction, so no
   * filing names it yet. Each page and prefix the rows share is read and written once. Only a row
   * a collaborative value may name, `named`, files its `insertions` row ({@link Filed}).
   */
  async insert(
    rows: readonly {
      table: string;
      id: string;
      ordinal: number;
      lineage: string;
      named: boolean;
    }[],
    counter: number,
    owner: string,
  ): Promise<void> {
    const pages = new Map<
      string,
      { table: string; prefix: string; page: number; entries: { counter: number; rowId: string }[] }
    >();
    const randoms = new Set<string>();
    for (const row of rows) {
      const parts = Insertions.minted(row.lineage);
      if (parts?.table !== row.table)
        throw claimRefused(
          `A replay's insert into ${row.table} claims ${row.lineage}, no id minted for it.`,
        );
      randoms.add(parts.random);
      const page = Math.floor(parts.counter / LIMITS.mintPage);
      const key = `${row.table}\u0000${parts.prefix}\u0000${page}`;
      const held = pages.get(key) ?? { table: row.table, prefix: parts.prefix, page, entries: [] };
      held.entries.push({ counter: parts.counter, rowId: row.id });
      pages.set(key, held);
    }
    await Promise.all([...randoms].map(async (random) => await this.#mint(random, owner)));
    await Promise.all(
      [...pages].map(async ([key, { table, prefix, page, entries }]) => {
        const held = await this.#page(key, table, prefix, page);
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
        this.#pages.set(key, Promise.resolve({ id, rows }));
      }),
    );
    for (const { table, id, ordinal, lineage, named } of rows)
      if (named)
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

  async #page(
    key: string,
    table: string,
    prefix: string,
    page: number,
  ): Promise<{ id: Id<"mints"> | null; rows: Doc<"mints">["rows"] }> {
    const held =
      this.#pages.get(key) ??
      this.db
        .query("mints")
        .withIndex("by_table_and_prefix_and_page", (q) =>
          q.eq("table", table).eq("prefix", prefix).eq("page", page),
        )
        .unique()
        .then((row) => (row === null ? { id: null, rows: [] } : { id: row._id, rows: row.rows }));
    this.#pages.set(key, held);
    return await held;
  }
}
