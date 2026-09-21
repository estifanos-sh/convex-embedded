import { ConvexError } from "convex/values";

import { MAX_ROWS, SEED_ACTOR } from "./bounds";
import { Cursor } from "./merge/cursor";
import { Effects } from "./merge/effect";
import { Fields, MAX_MERGE_FIELDS_PER_ROW } from "./merge/field";
import type { Doc, QueryCtx } from "./server";

type Field = Doc<"fields">;
type Address = { table: string; rowId: string };

const MAX_WITNESS_TAIL = 256;
const CONVEX_ARRAY_ELEMENTS = 8192;
const MAX_MERGE_WITNESSES = CONVEX_ARRAY_ELEMENTS;

/**
 * What a replica's mutation read of each collaborative field — its epoch and latest cursor — and
 * whether the deployment still stands where the replica read it.
 */
export class Witness {
  readonly #fields: Fields;
  readonly #effects: Effects;

  constructor(ctx: QueryCtx) {
    this.#fields = new Fields(ctx);
    this.#effects = new Effects(ctx);
  }

  async read(rows: readonly Address[]) {
    if (rows.length > MAX_ROWS) {
      throw new Error(`Embedded witness read accepts at most ${MAX_ROWS} rows.`);
    }
    return await Promise.all(
      rows.map(async (address) => {
        const fields = await this.#fields.list(address.table, address.rowId);
        if (fields === undefined) {
          throw new Error(
            `Embedded witness read accepts at most ${MAX_MERGE_FIELDS_PER_ROW} merge fields per row.`,
          );
        }
        return {
          ...address,
          merge: await Promise.all(
            fields
              .filter((field) => !field.detached)
              .map(async (field) => {
                const latest = await this.#effects.latest(field);
                return {
                  field: field.field,
                  epoch: field.epoch,
                  ...(latest === undefined ? {} : { cursor: Cursor.encode(latest) }),
                };
              }),
          ),
        };
      }),
    );
  }

  /**
   * Refuse a commit whose witnesses no longer hold: a field advanced past what the replica read
   * by an author other than the commit's own, or changed epoch, or appeared where the replica
   * saw none.
   */
  async assert(
    authors: ReadonlySet<string>,
    witnesses: readonly {
      table: string;
      rowId: string;
      field: string;
      epoch: number;
      cursor?: string;
      genesis: boolean;
    }[],
    targets: readonly Address[],
  ): Promise<void> {
    if (witnesses.length > MAX_MERGE_WITNESSES) {
      throw new Error(
        `Embedded commit accepts at most ${MAX_MERGE_WITNESSES} merge witnesses; this mutation read ` +
          `${witnesses.length} collaborative fields, so read fewer per mutation or split it.`,
      );
    }
    const seen = new Set<string>();
    let stale = false;
    for (const witness of witnesses) {
      const key = JSON.stringify([witness.table, witness.rowId, witness.field]);
      if (seen.has(key)) throw new Error("Embedded commit carries a duplicate merge witness.");
      seen.add(key);
      const current = await this.#fields.read(witness);
      const active = current && !current.detached ? current : null;
      const holds = active
        ? active.epoch === witness.epoch && (await this.#holds(active, witness.cursor, authors))
        : witness.genesis;
      stale ||= !holds;
    }
    if (stale) {
      throw new ConvexError({
        code: "EMBEDDED_REBASE",
        message: "An authoritative merge dependency advanced after the local mutation ran.",
        targets: targets.map(({ table, rowId }) => ({ table, rowId })),
      });
    }
  }

  async #holds(
    field: Field,
    cursor: string | undefined,
    authors: ReadonlySet<string>,
  ): Promise<boolean> {
    const latest = await this.#effects.latest(field);
    let floor: bigint | undefined;
    if (cursor !== undefined) {
      floor = Cursor.decode(cursor);
      if (floor === undefined) throw new Error("merge cursor is not a commit timestamp.");
    }
    if (latest === floor) return true;
    const tail = await this.#effects.tail(field, floor, MAX_WITNESS_TAIL + 1);
    if (tail.length > MAX_WITNESS_TAIL) return false;
    return tail.every((effect) => effect.actorId === SEED_ACTOR || authors.has(effect.actorId));
  }
}
