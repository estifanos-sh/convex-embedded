import { Hasher, Hex } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { hostedError } from "../../lib/error";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Rendered } from "./rendered";

/** A replica-minted id: its table, its random prefix, then a sixteen-digit hex counter. */
const MINTED = /^([^|]+)\|([0-9a-f]{16})([0-9a-f]{16})$/;

/** Consecutive counters one `mints` page holds. */
const MINT_PAGE = 32;

/**
 * A minted id's parts, or `undefined` for text no replica mints. A `mints` page files its counter
 * as a number, so a counter past what one holds exactly names no minted id.
 */
function minted(lineage: string) {
  const match = MINTED.exec(lineage);
  if (match === null) return undefined;
  const [, table, random, digits] = match;
  const counter = Number.parseInt(digits ?? "", 16);
  return table !== undefined && random !== undefined && Number.isSafeInteger(counter)
    ? { table, random, prefix: `${table}|${random}`, counter }
    : undefined;
}

const claimRefused = (message: string) => hostedError("EMBEDDED_INVALID_ARGUMENT", message);

/**
 * Rows' lineage (AGENTS.md "Identity and lifecycle laws", Row lineage) and the fields they name: a
 * row a replica inserted offline is named by the id that replica minted for it, every other row
 * by its hosted id, and a collaborative field by its `fieldRef`, the lineage key of its table,
 * its row's lineage id and its name, which never changes for the field's life. Each insert of a
 * replica-minted id files its row, and binds the id's prefix to the root of the replica that
 * minted it, which a reclaim's fresh replica keeps, so the records it moves still insert there.
 */
export class Lineage {
  constructor(protected readonly db: QueryCtx["db"]) {}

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
   * of a minted id files its row in the `mints` page of its counter: a value naming a thousand rows
   * reads a page per 32 counters, not a row each.
   */
  async hosted(rows: readonly { table: string; lineage: string }[]): Promise<(string | null)[]> {
    const found = new Map<string, string>();
    const prefixes = new Map<string, { table: string; prefix: string; pages: Set<number> }>();
    for (const { table, lineage } of rows) {
      const parts = minted(lineage);
      if (parts === undefined) continue;
      const key = `${table}\u0000${parts.prefix}`;
      const held = prefixes.get(key) ?? { table, prefix: parts.prefix, pages: new Set<number>() };
      held.pages.add(Math.floor(parts.counter / MINT_PAGE));
      prefixes.set(key, held);
    }
    const file = (table: string, prefix: string, held: Doc<"mints"> | null) => {
      for (const { counter, rowId } of held?.rows ?? [])
        found.set(`${table}\u0000${prefix}${counter.toString(16).padStart(16, "0")}`, rowId);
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
    await Promise.all(
      rows
        .filter(({ table, lineage }) => !found.has(`${table}\u0000${lineage}`))
        .map(async ({ table, lineage }) => {
          const insertion = await this.db
            .query("insertions")
            .withIndex("by_table_and_lineage", (q) => q.eq("table", table).eq("lineage", lineage))
            .unique();
          if (insertion !== null) found.set(`${table}\u0000${lineage}`, insertion.rowId);
        }),
    );
    return rows.map(({ table, lineage }) => found.get(`${table}\u0000${lineage}`) ?? null);
  }
}

/** Row lineage as a replay's inserts write it. */
export class Insertions extends Lineage {
  constructor(protected override readonly db: MutationCtx["db"]) {
    super(db);
  }

  /**
   * File the row a replay's insert made under the id its replica minted, once. That id must be one
   * minted for the row's table and name no other row: each `(table, lineage)` and each
   * `(table, prefix, counter)` names one row, and each prefix belongs to `owner`, the root of the
   * replica that first inserted under it.
   */
  async insert(
    row: { table: string; id: string; ordinal: number },
    counter: number,
    owner: string,
    lineage: string,
  ): Promise<void> {
    const parts = minted(lineage);
    if (parts?.table !== row.table)
      throw claimRefused(
        `A replay's insert into ${row.table} claims ${lineage}, no id minted for it.`,
      );
    const [existing, claimed] = await Promise.all([
      this.db
        .query("insertions")
        .withIndex("by_table_and_rowid", (q) => q.eq("table", row.table).eq("rowId", row.id))
        .unique(),
      this.db
        .query("insertions")
        .withIndex("by_table_and_lineage", (q) => q.eq("table", row.table).eq("lineage", lineage))
        .unique(),
    ]);
    if (claimed !== null && claimed.rowId !== row.id)
      throw claimRefused(`A replay claims ${lineage}, which already names another row.`);
    if (existing !== null) {
      if (existing.lineage === lineage) return;
      throw claimRefused(`A replay claims another lineage for ${row.table} ${row.id}.`);
    }
    const page = Math.floor(parts.counter / MINT_PAGE);
    const [binding, held] = await Promise.all([
      this.db
        .query("minters")
        .withIndex("by_prefix", (q) => q.eq("prefix", parts.random))
        .unique(),
      this.db
        .query("mints")
        .withIndex("by_table_and_prefix_and_page", (q) =>
          q.eq("table", row.table).eq("prefix", parts.prefix).eq("page", page),
        )
        .unique(),
    ]);
    if (binding !== null && binding.owner !== owner)
      throw claimRefused(`A replay claims ${lineage}, minted by another replica.`);
    if (held?.rows.some((entry) => entry.counter === parts.counter) === true)
      throw claimRefused(`A replay claims ${lineage}, whose counter names another row.`);
    if (binding === null) await this.db.insert("minters", { prefix: parts.random, owner });
    const entry = { counter: parts.counter, rowId: row.id };
    if (held === null)
      await this.db.insert("mints", {
        table: row.table,
        prefix: parts.prefix,
        page,
        rows: [entry],
      });
    else await this.db.patch("mints", held._id, { rows: [...held.rows, entry] });
    await this.db.insert("insertions", {
      table: row.table,
      rowId: row.id,
      owner,
      counter,
      ordinal: row.ordinal,
      lineage,
    });
    await new Rendered(this.db).mint(row.table, row.id, lineage);
  }
}
