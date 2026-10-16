import { decodeRoots, encodeRoots } from "../../sequence/v2/roots";
import { internal } from "../_generated/api";
import { Writer } from "../../sequence/id";
import { FOLD } from "../../sequence/v2/integrate";
import { Hashes } from "../../sequence/v2/view";
import type { Meter } from "../meter";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Branch, type Cursor, type Folded } from "./branch";
import { Ancestry } from "./ancestry";
import { Bytes } from "./bytes";
import { Floors } from "./floors";
import { Log } from "./log";
import { Rows } from "./rows";
import { Store } from "./store";
import { Ids } from "./ids";
import { Tops } from "./tops";
import { Tracks } from "./tracks";

/** A record's place among its writer's: the oldest it may fold (`since`) and its own counter. */
export interface Span {
  readonly since: number;
  readonly counter: number;
}

/**
 * A writer's `O` as a read takes it: the cursor it resumes from, the records past it, and its pin;
 * and `stand`, the floor, when the record stood below it.
 */
export interface Resumed<D extends QueryCtx["db"]> {
  readonly cursor: Cursor<D> | undefined;
  readonly folds: Folded[];
  readonly pin: number;
  readonly stand?: number;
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

  /**
   * The writer's record rows of the field read, in counter order, and the counters they cover:
   * every row in `#covered`, once a `Folds`.
   */
  #rows: Folded[] = [];
  #covered: readonly [number, number] | undefined;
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
   * The writer's `O` at `base` for a record with `span`: its records from `since` up to its own
   * counter, each a batch-mate of `mates` (the batch's writes of the field, in counter order) or a
   * row read (a record that wrote the field and merged or was Head'ed; any other has none), once a
   * `Folds`. Past its cursor when the cursor
   * stands at `base` from the same `since` and folded records before this one only, else whole.
   * Its pin is the record's floor, `min(base, bases of O)`. A write no record carries (a hosted
   * one) folds nothing.
   */
  async resume(
    writer: Writer,
    base: number,
    span: Span | undefined,
    mates: readonly Folded[],
  ): Promise<Resumed<D>> {
    if (span === undefined) return { cursor: undefined, folds: [], pin: base };
    const succeeded = await this.#succeeded(writer, base);
    if (succeeded !== undefined) {
      const folds = [...succeeded, ...(await this.#folds(writer, span.since, span.counter, mates))];
      return { cursor: undefined, folds, pin: Math.min(base, ...folds.map((held) => held.pin)) };
    }
    const row = await this.#row(writer);
    const cursor =
      row !== null && row.base === base && row.since === span.since && row.through < span.counter
        ? row
        : undefined;
    // canonical(base) already holds the writer's records placed at or below it: they fold nothing,
    // and their floors, which may stand below the field's, bound nothing.
    const start = await this.#lacking(
      writer,
      cursor === undefined ? span.since : cursor.through + 1,
      span.counter,
      base,
    );
    // The record's floor is the lowest of its base and the floors of the records it folds, each
    // placed at its own (§3.5). Those floors fall from the first of `O` to the last, but for a
    // record that resolved between two authorings, so the two ends bound it from above: a record
    // below the floor is known before its `O` is read, and one above it reads `O` whole anyway.
    const bound = Math.min(
      cursor?.pin ?? base,
      ...(await this.#ends(writer, start, span.counter, mates)),
    );
    let stand = await this.version(bound);
    if (stand <= bound) {
      const folds = await this.#folds(writer, start, span.counter, mates);
      const pin = Math.min(bound, ...folds.map((folded) => folded.pin));
      stand = await this.version(pin);
      if (stand <= pin)
        return {
          cursor: cursor === undefined ? undefined : this.#cursor(writer, cursor),
          folds,
          pin,
        };
    }
    // Below the floor the log no longer holds what the record and its folds stood on: they stand
    // on the floor's state (§8.3), each at the floor at least, so no frame reads through a run the
    // head has since dropped and purged. canonical(stand) already holds the writer's records placed
    // at or below it, so only those it lacks fold: a batch-mate, one still queued, or one placed
    // past it. A cursor written below the floor stands at it, so a later call standing at the same
    // floor folds on from it.
    const held = cursor !== undefined && cursor.pin === stand ? cursor : undefined;
    const from = await this.#lacking(
      writer,
      held === undefined ? span.since : held.through + 1,
      span.counter,
      stand,
    );
    const rest = await this.#folds(writer, from, span.counter, mates);
    return {
      cursor: held === undefined ? undefined : this.#cursor(writer, held),
      folds: rest.map((folded) => ({
        ...folded,
        base: Math.max(folded.base, stand),
        pin: Math.max(folded.pin, stand),
      })),
      pin: stand,
      stand,
    };
  }

  /** The versions read, by the seq asked for. */
  readonly #versions = new Map<number, number>();

  /**
   * The seq of the newest version at or below `seq`, or of the oldest held when none is: the
   * floor's, for a seq below it. Read once a seq.
   */
  async version(seq: number): Promise<number> {
    const held = this.#versions.get(seq);
    if (held !== undefined) return held;
    const read = await new Tops(this.db, this.field).seq(seq);
    this.#versions.set(seq, read);
    return read;
  }

  /**
   * The first counter of `from..to` from which every record of the writer's that wrote the field
   * is one canonical(`stand`) lacks: queued, or placed past `stand`. A writer's records of a field
   * are placed in counter order, so those placed at or below `stand` come first; the boundary is
   * found by halving, a record, its queue entry and its placement read a step, each by its exact
   * key, so a record standing below the floor reads no record it would not fold, however long its
   * writer's backlog, and nothing a batch placing other records writes.
   */
  async #lacking(writer: Writer, from: number, to: number, stand: number): Promise<number> {
    let low = from;
    let high = to;
    while (low < high) {
      const middle = Math.floor((low + high) / 2);
      const record = await this.db
        .query("records")
        .withIndex("by_field_and_hex_and_counter", (q) =>
          q
            .eq("field", this.field)
            .eq("hex", writer.hex)
            .gte("counter", middle)
            .lt("counter", high),
        )
        .first();
      if (record === null) {
        high = middle;
        continue;
      }
      const queued = await this.db
        .query("queue")
        .withIndex("by_record", (q) => q.eq("record", record._id))
        .first();
      // A record neither queued nor placed was placed below the floor, its placement swept.
      const lacked = queued !== null || ((await this.#placed(writer, record.counter)) ?? 0) > stand;
      if (lacked) high = middle;
      else low = record.counter + 1;
    }
    return low;
  }

  /**
   * For a writer a reclaim gave its replica, the entries the writers it succeeded placed past
   * `base`, in order, as they placed them: the records its device held pending when it authored
   * the record, which its `B` folds first (§3.5). A writer a reclaim retired places nothing more,
   * so its placements past the base are read whole, and then the log rows at them; its `B` takes no
   * cursor.
   */
  async #succeeded(writer: Writer, base: number): Promise<Folded[] | undefined> {
    const ancestors = await new Ancestry(this.db).of(writer);
    if (ancestors.length === 0) return undefined;
    const seqs: number[] = [];
    for (const ancestor of ancestors)
      for await (const placed of this.db
        .query("placements")
        .withIndex("by_field_and_hex_and_counter", (q) =>
          q.eq("field", this.field).eq("hex", ancestor.hex),
        )
        .order("desc")) {
        if (placed.seq <= base) break;
        seqs.push(placed.seq);
      }
    const out: Folded[] = [];
    for (const row of await new Log(this.db, this.field).at(seqs.sort((a, b) => a - b))) {
      const owner = new Writer(Bytes.of(row.head?.writer ?? row.writer));
      if (row.changes === undefined) continue;
      out.push({
        counter: row.head?.counter ?? row.counter,
        base: row.base,
        pin: row.pin ?? row.base,
        edits: Rows.changes(row),
        writer: owner,
        clock: row.clock ?? 0,
        merged: row.head === undefined,
      });
    }
    return out;
  }

  /** The seq a batch placed the writer's record `counter` at, if it was placed and not swept. */
  async #placed(writer: Writer, counter: number): Promise<number | undefined> {
    const placed = await this.db
      .query("placements")
      .withIndex("by_field_and_hex_and_counter", (q) =>
        q.eq("field", this.field).eq("hex", writer.hex).eq("counter", counter),
      )
      .unique();
    return placed?.seq;
  }

  /** The floors of the first and the last of the records `from..to` that wrote the field. */
  async #ends(
    writer: Writer,
    from: number,
    to: number,
    mates: readonly Folded[],
  ): Promise<number[]> {
    const range = () =>
      this.db
        .query("records")
        .withIndex("by_field_and_hex_and_counter", (q) =>
          q.eq("field", this.field).eq("hex", writer.hex).gte("counter", from).lt("counter", to),
        );
    const [first, last] = await Promise.all([range().first(), range().order("desc").first()]);
    const out = [first, last].flatMap((row) => (row === null ? [] : [row.pin ?? row.base]));
    for (const mate of Folds.#within(mates, from, to)) out.push(mate.pin);
    return out;
  }

  /**
   * The records `from..to` (exclusive), in order: a batch-mate as it will merge, else its row. Rows
   * are read once a `Folds`, only past the counters an earlier read covered.
   */
  async #folds(
    writer: Writer,
    from: number,
    to: number,
    mates: readonly Folded[],
  ): Promise<Folded[]> {
    if (from < to) await this.#cover(writer, from, to);
    const rows = Folds.#within(this.#rows, from, to);
    const batched = Folds.#within(mates, from, to);
    const out: Folded[] = [];
    let at = 0;
    for (const mate of batched) {
      for (; at < rows.length && (rows[at] as Folded).counter < mate.counter; at++)
        out.push(rows[at] as Folded);
      if (at < rows.length && (rows[at] as Folded).counter === mate.counter) at++;
      out.push(mate);
    }
    for (; at < rows.length; at++) out.push(rows[at] as Folded);
    return out;
  }

  /** Read the writer's record rows of `from..to` that no earlier read covered. */
  async #cover(writer: Writer, from: number, to: number): Promise<void> {
    const branch = new Branch(this.db, this.field);
    const covered = this.#covered;
    if (covered === undefined) {
      this.#rows = await branch.folds(writer, from, to);
      this.#covered = [from, to];
      return;
    }
    const [low, high] = covered;
    if (from < low) this.#rows = [...(await branch.folds(writer, from, low)), ...this.#rows];
    if (to > high) this.#rows.push(...(await branch.folds(writer, high, to)));
    this.#covered = [Math.min(from, low), Math.max(to, high)];
  }

  /** The records of `held`, in counter order, whose counters fall in `from..to`. */
  static #within(this: void, held: readonly Folded[], from: number, to: number): readonly Folded[] {
    const first = Folds.#search(held, from);
    return held.slice(first, Folds.#search(held, to, first));
  }

  /** The index of the first of `held`, in counter order, at or past `counter`. */
  static #search(this: void, held: readonly Folded[], counter: number, low = 0): number {
    let high = held.length;
    while (low < high) {
      const middle = (low + high) >>> 1;
      if ((held[middle] as Folded).counter < counter) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  #cursor(writer: Writer, row: Doc<"folds">): Cursor<D> {
    return {
      key: `${row.base}:${row.since}:${row.through}`,
      folded: row.folded,
      open: async () => {
        const store = new Store(this.db, this.field, row.space, FOLD + row.through, "");
        const version = await new Tops(this.db, this.field).at(row.base);
        return await Branch.open(
          store,
          decodeRoots(Bytes.of(row.roots)),
          Tracks.decode(row.tracks),
          row.rich === true,
          new Ids(this.db, this.field, version.seq),
        );
      },
    };
  }

  /**
   * Write the writer's cursor at `base` for the records `since..through` (`sequencer.fold`): from
   * its cursor when it continues, folding only the records past it, else from canonical at `base`
   * into a space of its own, the old cursor's space handed to the field's collection
   * (`foldSpaces`), so a replacement writes one row whatever the old cursor holds. Only the pages
   * the fold changed are written.
   */
  static async write(
    this: void,
    ctx: MutationCtx,
    field: string,
    writer: Writer,
    base: number,
    since: number,
    through: number,
  ): Promise<void> {
    if (through < since || (await new Ancestry(ctx.db).of(writer)).length > 0) return;
    const db = ctx.db;
    const fold = new Folds(db, field);
    const old = await fold.#row(writer);
    const { cursor, folds, pin, stand } = await fold.resume(
      writer,
      base,
      { since, counter: through + 1 },
      [],
    );
    const kept = cursor === undefined ? null : old;
    if (kept === null && old !== null) {
      await db.insert("foldSpaces", { field, space: old.space });
      await db.delete(old._id);
      await ctx.scheduler.runAfter(0, internal.sequencer.collect, {
        field,
        floor: await new Floors(db).of(field),
      });
    }
    const empty = new ArrayBuffer(0);
    const id =
      kept?._id ??
      (await db.insert("folds", {
        field,
        writer: writer.hex,
        space: "",
        base,
        since,
        through,
        folded: 0,
        pin,
        roots: empty,
        tracks: empty,
      }));
    const space = kept?.space ?? `fold:${id}`;
    const branch = new Branch(db, field, space);
    const { descent } = await branch.branch(writer, base, folds, cursor, stand);
    const store = descent.store;
    store.stamp(FOLD + through);
    const roots = await descent.run((text) => text.persist(store, new Hashes()));
    const text = descent.text;
    await store.flush();
    await db.replace(id, {
      field,
      writer: writer.hex,
      space,
      base,
      since,
      through,
      folded: (cursor?.folded ?? 0) + folds.length,
      pin,
      roots: Bytes.buffer(encodeRoots(roots)),
      tracks: Tracks.encode({ overrides: text.overrides, marks: text.marks }),
      ...(text.rich === undefined ? {} : { rich: true }),
    });
  }

  /**
   * Delete the spaces replaced cursors left (`foldSpaces`) and the cursors standing below `floor`,
   * which no record of their writer reads again, as many rows as `meter` leaves room for: a space's
   * pages first and its row last, so a slice the meter cuts finds it again. Answers whether any
   * remains, for the next slice.
   */
  static async collect(
    this: void,
    db: MutationCtx["db"],
    field: string,
    floor: number,
    meter: Meter,
  ): Promise<boolean> {
    for (;;) {
      const row =
        (await db
          .query("foldSpaces")
          .withIndex("by_field", (q) => q.eq("field", field))
          .first()) ??
        (await db
          .query("folds")
          .withIndex("by_field_and_base", (q) => q.eq("field", field).lt("base", floor))
          .first());
      if (row === null) return false;
      for (const table of ["orderPages", "viewPages"] as const)
        for (;;) {
          const room = await meter.room(Number.POSITIVE_INFINITY);
          if (room === 0) return true;
          const pages = await db
            .query(table)
            .withIndex("by_field_and_space_and_position_and_from", (q) =>
              q.eq("field", field).eq("space", row.space),
            )
            .take(room);
          for (const page of pages) await db.delete(page._id);
          if (pages.length < room) break;
        }
      if ((await meter.room(1)) === 0) return true;
      await db.delete(row._id);
    }
  }
}
