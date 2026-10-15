import { decodeRoots, encodeRoots } from "../../sequence/v2/roots";
import type { Writer } from "../../sequence/id";
import { FOLD } from "../../sequence/v2/integrate";
import { Hashes } from "../../sequence/v2/view";
import type { Meter } from "../meter";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Branch, type Cursor, type Folded } from "./branch";
import { Bytes } from "./bytes";
import { Store } from "./store";
import { Tracks } from "./tracks";

/** A writer's `O` as a read takes it: the cursor it resumes from, the records past it, and its pin. */
export interface Resumed<D extends QueryCtx["db"]> {
  readonly cursor: Cursor<D> | undefined;
  readonly folds: Folded[];
  readonly pin: number;
}

/**
 * A writer's fold cursor of a text (architecture v2 §2.5): its `B` at a base with its pending
 * records through a counter folded, as a root over the rows the fold changed, which live in the
 * writer's own space (`fold:<writer>`) at `FOLD` past that counter, every other row read from the
 * shared tree. A push call its meter cut writes it, so the next resumes from it and folds only its
 * own records: a drain folds each record into a cursor once, whatever the calls it is cut into.
 */
export class Folds<D extends QueryCtx["db"] = QueryCtx["db"]> {
  constructor(
    private readonly db: D,
    private readonly field: string,
  ) {}

  static space(this: void, writer: Writer): string {
    return `fold:${writer.hex}`;
  }

  /** The record rows read, by counter: none where the record wrote no row of the field. */
  readonly #read = new Map<number, Folded | null>();
  /** The cursor read, once a read asked for it. */
  #held: Doc<"folds"> | null | undefined;

  async #row(writer: Writer): Promise<Doc<"folds"> | null> {
    this.#held ??= await this.db
      .query("folds")
      .withIndex("by_field_and_writer", (q) => q.eq("field", this.field).eq("writer", writer.hex))
      .unique();
    return this.#held;
  }

  /**
   * The writer's `O` at `base` for the records `pending` names (its counters in order), each a
   * batch-mate `mates` holds or a row read, once a `Folds`: past its cursor when the cursor stands
   * at `base` and `pin` and folded exactly the pending counters up to its own (`since..through`),
   * else whole.
   */
  async resume(
    writer: Writer,
    base: number,
    pending: readonly number[],
    mates: (counter: number) => Folded | undefined,
  ): Promise<Resumed<D>> {
    const row = await this.#row(writer);
    const through = row !== null && Folds.#continues(row, base, pending) ? row.through : undefined;
    if (row !== null && through !== undefined) {
      const folds = await this.#folds(writer, pending, mates, through);
      const pin = Math.min(base, row.pin, ...folds.map((folded) => folded.base));
      if (pin === row.pin) return { cursor: this.#cursor(writer, row), folds, pin };
    }
    const folds = await this.#folds(writer, pending, mates, Number.NEGATIVE_INFINITY);
    return { cursor: undefined, folds, pin: Math.min(base, ...folds.map((folded) => folded.base)) };
  }

  /** The records of `pending` past `past`, in order: a batch-mate as it will merge, else its row. */
  async #folds(
    writer: Writer,
    pending: readonly number[],
    mates: (counter: number) => Folded | undefined,
    past: number,
  ): Promise<Folded[]> {
    const later = pending.filter((counter) => counter > past);
    const unread = later.filter(
      (counter) => mates(counter) === undefined && !this.#read.has(counter),
    );
    for (const counter of unread) this.#read.set(counter, null);
    for (const folded of await new Branch(this.db, this.field).folds(writer, unread))
      this.#read.set(folded.counter, folded);
    return later.flatMap((counter) => {
      const folded = mates(counter) ?? this.#read.get(counter);
      return folded === undefined || folded === null ? [] : [folded];
    });
  }

  /** Whether `row` folded exactly the counters `pending` names up to its own, at `base`. */
  static #continues(
    this: void,
    row: Doc<"folds">,
    base: number,
    pending: readonly number[],
  ): boolean {
    if (row.base !== base) return false;
    let low = Number.POSITIVE_INFINITY;
    let count = 0;
    for (const counter of pending)
      if (counter <= row.through) {
        low = Math.min(low, counter);
        count += 1;
      }
    return low === row.since && count === row.through - row.since + 1;
  }

  #cursor(writer: Writer, row: Doc<"folds">): Cursor<D> {
    return {
      key: `${row.base}:${row.since}:${row.through}`,
      folded: row.folded,
      open: async () => {
        const store = new Store(this.db, this.field, Folds.space(writer), FOLD + row.through, "");
        const text = await Branch.open(
          store,
          decodeRoots(Bytes.of(row.roots)),
          Tracks.decode(row.tracks),
        );
        return { text, store };
      },
    };
  }

  /**
   * Write the writer's cursor at `base` through the last of `pending` (`sequencer.fold`): from its
   * cursor when it continues, folding only the records past it, else from canonical at `base`, its
   * old cursor's rows deleted first. Only the pages the fold changed are written.
   */
  static async write(
    this: void,
    ctx: MutationCtx,
    field: string,
    writer: Writer,
    base: number,
    pending: readonly number[],
  ): Promise<void> {
    if (pending.length === 0) return;
    const db = ctx.db;
    const fold = new Folds(db, field);
    const old = await fold.#row(writer);
    const { cursor, folds, pin } = await fold.resume(writer, base, pending, () => undefined);
    if (cursor === undefined && old !== null) await Folds.#delete(db, field, old);
    const branch = new Branch(db, field, Folds.space(writer));
    const { text, store } = await branch.branch(writer, base, pin, folds, cursor);
    const through = Math.max(...pending);
    const since = Math.min(...pending);
    store.stamp(FOLD + through);
    const roots = text.persist(store, new Hashes());
    await store.flush();
    const row = {
      field,
      writer: writer.hex,
      base,
      since,
      through,
      folded: (cursor?.folded ?? 0) + folds.length,
      pin,
      roots: Bytes.buffer(encodeRoots(roots)),
      tracks: Tracks.encode({ overrides: text.overrides, marks: text.marks }),
    };
    const kept = cursor === undefined ? null : old;
    if (kept === null) await db.insert("folds", row);
    else await db.replace(kept._id, row);
  }

  /** Delete a cursor and every row of its space. */
  static async #delete(
    this: void,
    db: MutationCtx["db"],
    field: string,
    row: Doc<"folds">,
  ): Promise<void> {
    const space = `fold:${row.writer}`;
    for (const table of ["orderPages", "viewPages"] as const)
      for await (const page of db
        .query(table)
        .withIndex("by_field_and_space_and_position_and_from", (q) =>
          q.eq("field", field).eq("space", space),
        ))
        await db.delete(page._id);
    await db.delete(row._id);
  }

  /**
   * Delete the cursors standing below `floor`, which no record of their writer reads again, as many
   * as `meter` leaves room for.
   */
  static async collect(
    this: void,
    db: MutationCtx["db"],
    field: string,
    floor: number,
    meter: Meter,
  ): Promise<void> {
    for (;;) {
      if ((await meter.room(1)) === 0) return;
      const row = await db
        .query("folds")
        .withIndex("by_field_and_base", (q) => q.eq("field", field).lt("base", floor))
        .first();
      if (row === null) return;
      await Folds.#delete(db, field, row);
    }
  }
}
