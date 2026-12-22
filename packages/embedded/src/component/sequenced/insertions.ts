import { Rows } from "../../lib/rows";
import { Cells } from "../../lib/cells";
import { hostedError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Writer } from "../../sequence/writer";
import type { Doc, Id, MutationCtx } from "../server";
import { Lineage, type Span } from "./lineage";
import { Taken } from "./taken";
import type { Filed, Lookup } from "../../../../../docs/spec/fields/lineage.yaml";
import type { Prefix } from "../../../../../docs/spec/fields/ids.yaml";
import type { Chained } from "../../../../../docs/spec/sync/push.yaml";

interface Page {
  table: string;
  prefix: string;
  page: number;
  entries: { counter: number; rowId: string }[];
}

const claimRefused = (message: string) => hostedError("EMBEDDED_INVALID_ARGUMENT", message);

type Minted = Pick<Doc<"mints">, "_id" | "page" | "rows">;

interface Held {
  id: Id<"mints"> | null;
  rows: Doc<"mints">["rows"];
}

/** {@link Filed}; docs/spec/sync/retention.yaml, Lineage */
export class Insertions extends Lineage {
  readonly #pages = new Cells<Held>();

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
    const pages = new Cells<Page>();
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
        last = pages.get(parts.table, parts.prefix, String(page)) ?? {
          table: parts.table,
          prefix: parts.prefix,
          page,
          entries: [],
        };
        pages.set(parts.table, parts.prefix, String(page), last);
      }
      last.entries.push({ counter: parts.counter, rowId: id });
    }
    const each = [...pages.entries()].map(([, , , held]) => held);
    await this.#read(each);
    await Promise.all(
      each.map(async ({ table, prefix, page, entries }) => {
        const held = this.#pages.get(table, prefix, String(page)) ?? { id: null, rows: [] };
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
        this.#pages.set(table, prefix, String(page), { id, rows });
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

  /** {@link Lookup}, {@link Chained} */
  #ranges(pages: Iterable<Pick<Page, "table" | "prefix" | "page">>): Span[] {
    const prefixes = new Rows<number[]>();
    for (const { table, prefix, page } of pages) prefixes.group(table, prefix, page);
    return [...prefixes.entries()].flatMap(([table, prefix, group]) =>
      Lineage.runs(group, (page) => !this.#pages.has(table, prefix, String(page))).map((run) => ({
        table,
        prefix,
        ...run,
      })),
    );
  }

  /** {@link Chained}; docs/spec/fields/log.yaml, Snapshot */
  asked(minted: string): Span[] {
    const pages = new Cells<Pick<Page, "table" | "prefix" | "page">>();
    for (const lineage of minted.length === 0 ? [] : minted.split(",")) {
      const parts = Insertions.minted(lineage);
      if (parts === undefined) continue;
      const page = Math.floor(parts.counter / LIMITS.mintPage);
      pages.set(parts.table, parts.prefix, String(page), {
        table: parts.table,
        prefix: parts.prefix,
        page,
      });
    }
    return this.#ranges([...pages.entries()].map(([, , , held]) => held));
  }

  /** {@link Chained} */
  know(ranges: readonly Span[], found: readonly (readonly Minted[])[]): void {
    for (const [at, { table, prefix, first, last }] of ranges.entries()) {
      for (let page = first; page <= last; page += 1)
        this.#pages.set(table, prefix, String(page), { id: null, rows: [] });
      for (const row of found[at] ?? [])
        this.#pages.set(table, prefix, String(row.page), { id: row._id, rows: row.rows });
    }
  }

  /** {@link Lookup}, {@link Chained} */
  async #read(pages: Iterable<Page>): Promise<void> {
    const ranges = this.#ranges(pages);
    this.know(
      ranges,
      await Promise.all(ranges.map(async (range) => await Lineage.pages(this.db, range))),
    );
  }
}
