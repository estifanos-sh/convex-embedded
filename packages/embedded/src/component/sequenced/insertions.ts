import { hostedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Writer } from "../../sequence/writer";
import type { Doc, Id, MutationCtx } from "../server";
import { Lineage } from "./lineage";
import { Taken } from "./taken";
import type { Filed, Lookup } from "../../../../../docs/spec/fields/lineage.yaml";
import type { Prefix } from "../../../../../docs/spec/fields/ids.yaml";

interface Page {
  table: string;
  prefix: string;
  page: number;
  entries: { counter: number; rowId: string }[];
}

const claimRefused = (message: string) => hostedError("EMBEDDED_INVALID_ARGUMENT", message);

interface Held {
  id: Id<"mints"> | null;
  rows: Doc<"mints">["rows"];
}

/** {@link Filed}; docs/spec/sync/retention.yaml, Lineage */
export class Insertions extends Lineage {
  readonly #pages = new Map<string, Held>();

  constructor(protected override readonly db: MutationCtx["db"]) {
    super(db);
  }

  async insert(
    minted: string,
    taken: string,
    filed: ReadonlySet<string>,
    counter: number,
    owner: string,
    writer: Writer,
    identity: string | undefined,
  ): Promise<void> {
    const pages = new Map<string, Page>();
    const ids = Taken.decode(taken);
    const rows: { table: string; id: string; ordinal: number; lineage: string }[] = [];
    /** {@link Prefix} */
    const prefix = writer.prefix;
    const owned = new Map<string, boolean>([[prefix, true]]);
    let last: Page | undefined;
    for (const [ordinal, lineage] of (minted.length === 0 ? [] : minted.split(",")).entries()) {
      const id = ids[ordinal];
      if (id === undefined || id === null || lineage.length === 0) continue;
      const parts = Insertions.minted(lineage);
      if (parts === undefined)
        throw claimRefused(`A replay's insert claims ${lineage}, no id minted for it.`);
      let owns = owned.get(parts.random);
      if (owns === undefined) {
        owns = await this.#owns(owner, identity, parts.random);
        owned.set(parts.random, owns);
      }
      if (!owns)
        throw claimRefused(`A replay claims an id under ${parts.random}, no prefix of its root.`);
      if (filed.has(parts.table)) rows.push({ table: parts.table, id, ordinal, lineage });
      const page = Math.floor(parts.counter / LIMITS.mintPage);
      if (last?.page !== page || last.prefix !== parts.prefix) {
        const key = `${parts.table}\u0000${parts.prefix}\u0000${page}`;
        last = pages.get(key) ?? { table: parts.table, prefix: parts.prefix, page, entries: [] };
        pages.set(key, last);
      }
      last.entries.push({ counter: parts.counter, rowId: id });
    }
    await this.#read(pages.values());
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

  /** {@link Prefix} */
  async #owns(root: string, identity: string | undefined, prefix: string): Promise<boolean> {
    const row = await this.db
      .query("admissions")
      .withIndex("by_root_and_prefix", (q) => q.eq("root", root).eq("prefix", prefix))
      .first();
    return row !== null && row.identity === identity;
  }

  /** {@link Lookup} */
  async #read(pages: Iterable<Page>): Promise<void> {
    const prefixes = Map.groupBy(pages, ({ table, prefix }) => `${table}\u0000${prefix}`);
    const ranges = [...prefixes.values()].flatMap((group) => {
      const [{ table, prefix }] = group;
      return Lineage.runs(
        group.map(({ page }) => page),
        (page) => !this.#pages.has(`${table}\u0000${prefix}\u0000${page}`),
      ).map((run) => ({ table, prefix, ...run }));
    });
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
