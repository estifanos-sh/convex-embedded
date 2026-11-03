import { encodeRoots } from "../../sequence/v2/roots";
import { Writer } from "../../sequence/id";
import type { Kind } from "../../sequence/schema";
import { FOLD } from "../../sequence/v2/integrate";
import { Hashes } from "../../sequence/v2/view";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Branch, type Cursor, type Folded } from "./branch";
import { Ancestry } from "./ancestry";
import { Bytes } from "./bytes";
import { Composite } from "./composite";
import { Floors } from "./floors";
import { Log } from "./log";
import { Rows } from "./rows";
import { Sweeps } from "./sweeps";
import { Tops } from "./tops";
import { Tracks } from "./tracks";
import type { Deployment } from "../../../../../docs/spec/fields/base.yaml";
import type { Cursor as CursorLaw } from "../../../../../docs/spec/fields/cost.yaml";
import type { Floored, RecordFloor } from "../../../../../docs/spec/fields/pins.yaml";
import type { Meets } from "../../../../../docs/spec/fields/sequencer.yaml";

/**
 * A record's place among its writer's: the oldest it may fold (`since`) and its own counter; `head`
 * at a field its device did not name ({@link Deployment}).
 */
export interface Span {
  readonly since: number;
  readonly counter: number;
  readonly head?: true;
}

/**
 * A writer's `O` as a read takes it: the cursor it resumes from, the records past it, and its pin;
 * and `stand`, the floor, when the record stood below it.
 */
export interface Resumed {
  /** The seq `B` stands on: the base asked for, or the newest base of the records it folds. */
  readonly base: number;
  readonly cursor: Cursor | undefined;
  readonly folds: Folded[];
  readonly pin: number;
  readonly stand?: number;
}

/**
 * A writer's fold cursor of a field ({@link CursorLaw}): its `B` at a base with its pending
 * records through a counter folded, as tops over the rows the fold changed, which live in the
 * cursor's own space (`fold:<id>`) at `FOLD` past that counter, every other row read from the
 * shared tree. A push call its meter cut writes it, so the next resumes from it and folds only its
 * own records: a drain folds each record into a cursor once, whatever the calls it is cut into.
 */
export class Folds<D extends QueryCtx["db"] = QueryCtx["db"]> {
  constructor(
    private readonly db: D,
    private readonly field: string,
    private readonly tops = new Tops(db, field),
    private readonly ancestry = new Ancestry(db),
  ) {}

  /**
   * The writer's record rows of the field read, in counter order, and the counters they cover:
   * every row in `#covered`, once a `Folds`.
   */
  #rows: Folded[] = [];
  #covered: readonly [number, number] | undefined;
  /** A range of the writer's record rows `#ends` read whole. */
  #known: { readonly from: number; readonly to: number; readonly rows: Folded[] } | undefined;
  /** The cursor read, once a read asked for it. */
  #held: Doc<"folds"> | null | undefined;
  /** Each `#lacking` that met a lacking record, by writer, `from` and `stand`: a later `to` answers the same. */
  readonly #lacks = new Map<string, { readonly to: number; readonly low: number }>();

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
   * stands at `base` and folded records before this one only, from the same `since` or an earlier
   * one past which canonical(`base`) lacks none of the writer's records before this `since`, so the
   * records the cursor folded beyond this record's own fold nothing; else whole.
   * Its pin is the record's floor, `min(base, bases of O)`. A write no record carries (a hosted
   * one) folds nothing.
   */
  async resume(
    writer: Writer,
    base: number,
    span: Span | undefined,
    mates: readonly Folded[],
  ): Promise<Resumed> {
    const from =
      span?.head === true
        ? { since: await this.#since(writer, span.since, base), counter: span.counter }
        : span;
    const resumed = await this.#resume(writer, base, from, mates);
    const newest = Math.max(resumed.stand ?? base, ...resumed.folds.map((held) => held.base));
    if (newest <= (resumed.stand ?? base)) return resumed;
    return await this.#resume(writer, await this.#standing(newest), from, mates);
  }

  /** {@link Deployment} */
  async #since(writer: Writer, since: number, base: number): Promise<number> {
    const prior = await this.db
      .query("records")
      .withIndex("by_field_and_hex_and_counter", (q) =>
        q.eq("field", this.field).eq("hex", writer.hex).lt("counter", since),
      )
      .order("desc")
      .first();
    if (prior === null || !(await this.#lacked(writer, prior, base))) return since;
    return await this.#lacking(writer, 0, since, base);
  }

  /**
   * The seq a `B` asked at `seq` stands on: itself, or the floor's version below the floor.
   * See {@link Floored} ({@link RecordFloor}).
   */
  async #standing(seq: number): Promise<number> {
    return Math.max(seq, await this.tops.seq(seq));
  }

  async #resume(
    writer: Writer,
    base: number,
    span: Span | undefined,
    mates: readonly Folded[],
  ): Promise<Resumed> {
    if (span === undefined) return { base, cursor: undefined, folds: [], pin: base };
    const succeeded = await this.#succeeded(writer, base);
    if (succeeded !== undefined) {
      const folds = [...succeeded, ...(await this.#folds(writer, span.since, span.counter, mates))];
      return {
        base,
        cursor: undefined,
        folds,
        pin: Math.min(base, ...folds.map((held) => held.pin)),
      };
    }
    const row = await this.#row(writer);
    const cursor =
      row !== null &&
      row.base === base &&
      row.through < span.counter &&
      (row.since === span.since ||
        (row.since < span.since &&
          (await this.#lacking(writer, row.since, span.since, base)) === span.since))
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
    // placed at its own. Those floors fall from the first of `O` to the
    // last, but for a record that resolved between two authorings, so the two ends bound it from
    // above: a record below the floor is known before its `O` is read, and one above it reads `O`
    // whole anyway.
    const bound = Math.min(
      cursor?.pin ?? base,
      ...(await this.#ends(writer, start, span.counter, mates)),
    );
    let stand = await this.#stood(bound, base);
    if (stand <= bound) {
      const folds = await this.#folds(writer, start, span.counter, mates);
      const pin = Math.min(bound, ...folds.map((folded) => folded.pin));
      stand = await this.#stood(pin, base);
      if (stand <= pin)
        return {
          base,
          cursor: cursor === undefined ? undefined : this.#cursor(cursor),
          folds,
          pin,
        };
    }
    // Below the floor the log no longer holds what the record and its folds stood on: they stand on
    // the floor's state, each at the floor at least, so no frame reads
    // through a run the head has since dropped and purged. canonical(stand) already holds the
    // writer's records placed at or below it, so only those it lacks fold: a batch-mate, one still
    // queued, or one placed past it. A cursor written below the floor stands at it, so a later call
    // standing at the same floor folds on from it.
    const held = cursor !== undefined && cursor.pin === stand ? cursor : undefined;
    const from = await this.#lacking(
      writer,
      held === undefined ? span.since : held.through + 1,
      span.counter,
      stand,
    );
    const rest = await this.#folds(writer, from, span.counter, mates);
    return {
      base,
      cursor: held === undefined ? undefined : this.#cursor(held),
      folds: rest.map((folded) => ({
        ...folded,
        base: Math.max(folded.base, stand),
        pin: Math.max(folded.pin, stand),
      })),
      pin: stand,
      stand,
    };
  }

  /** {@link Floored} */
  async #stood(seq: number, base: number): Promise<number> {
    if (seq > 0 || base === 0) return await this.tops.seq(seq);
    const floor = await new Floors(this.db).of(this.field);
    return floor === 0 ? 0 : await this.tops.seq(floor);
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
    const key = `${writer.hex}:${from}:${stand}`;
    const known = this.#lacks.get(key);
    if (known !== undefined && known.to <= to) return known.low;
    let low = from;
    let high = to;
    let lacked = false;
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
      if (await this.#lacked(writer, record, stand)) {
        high = middle;
        lacked = true;
      } else low = record.counter + 1;
    }
    if (lacked) this.#lacks.set(key, { to, low });
    return low;
  }

  async #lacked(writer: Writer, record: Doc<"records">, stand: number): Promise<boolean> {
    const queued = await this.db
      .query("queue")
      .withIndex("by_record", (q) => q.eq("record", record._id))
      .first();
    // Neither queued nor placed: placed past 0 and below the floor, its placement swept.
    return queued !== null || ((await this.#placed(writer, record.counter)) ?? 1) > stand;
  }

  /**
   * For a writer a reclaim gave its replica, the entries the writers it succeeded placed past
   * `base`, in order, as they placed them: the records its device held pending when it authored
   * the record, which its `B` folds first. A writer a reclaim retired places nothing more,
   * so its placements past the base are read whole, and then the log rows at them; its `B` takes no
   * cursor.
   */
  async #succeeded(writer: Writer, base: number): Promise<Folded[] | undefined> {
    const ancestors = await this.ancestry.of(writer);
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

  /**
   * The floors of the first and the last of the records `from..to` that wrote the field. Ends that
   * are the whole range, two records or fewer, are its rows, which its fold then reads no more.
   */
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
    const head = await range().take(2);
    const last = head.length < 2 ? head.at(-1) : await range().order("desc").first();
    if (last === undefined || last?._id === head.at(-1)?._id)
      this.#known = { from, to, rows: head.map(Branch.folded) };
    const out = [head[0], last].flatMap((row) => (row ? [row.pin ?? row.base] : []));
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
      for (let row = rows[at]; row !== undefined && row.counter < mate.counter; row = rows[++at])
        out.push(row);
      if (rows[at]?.counter === mate.counter) at++;
      out.push(mate);
    }
    for (let row = rows[at]; row !== undefined; row = rows[++at]) out.push(row);
    return out;
  }

  /** Read the writer's record rows of `from..to` that no earlier read covered. */
  async #cover(writer: Writer, from: number, to: number): Promise<void> {
    const covered = this.#covered;
    if (covered === undefined) {
      this.#rows = await this.#read(writer, from, to);
      this.#covered = [from, to];
      return;
    }
    const [low, high] = covered;
    if (from < low) this.#rows = [...(await this.#read(writer, from, low)), ...this.#rows];
    if (to > high) this.#rows.push(...(await this.#read(writer, high, to)));
    this.#covered = [Math.min(from, low), Math.max(to, high)];
  }

  /** The writer's record rows of `from..to`: those `#ends` read when they are the whole range. */
  async #read(writer: Writer, from: number, to: number): Promise<Folded[]> {
    const known = this.#known;
    if (known !== undefined && known.from <= from && to <= known.to)
      return [...Folds.#within(known.rows, from, to)];
    return await new Branch(this.db, this.field).folds(writer, from, to);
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
      const row = held[middle];
      if (row !== undefined && row.counter < counter) low = middle + 1;
      else high = middle;
    }
    return low;
  }

  #cursor(row: Doc<"folds">): Cursor {
    return { key: `${row.base}:${row.since}:${row.through}`, folded: row.folded, row };
  }

  /**
   * The cursors a call its meter cut hands on (`sequencer.fold`), `records` in counter order: for
   * each field they wrote, the writer's cursor at the base of the last of them that wrote it,
   * folding from that record's `since` ({@link CursorLaw}). A later record's `since` may pass a
   * record of the writer's that this base lacks, whose items a fold from it would never hold.
   */
  static async hand(
    this: void,
    ctx: MutationCtx,
    writer: Writer,
    records: readonly Span[],
  ): Promise<void> {
    const last = new Map<string, { readonly base: number; readonly since: number }>();
    for (const { counter, since } of records)
      for await (const row of ctx.db
        .query("records")
        .withIndex("by_hex_and_counter_and_field", (q) =>
          q.eq("hex", writer.hex).eq("counter", counter),
        ))
        if (row.pin !== undefined) last.set(row.field, { base: row.base, since });
    const through = Math.max(...records.map((record) => record.counter));
    for (const [field, { base, since }] of last)
      await Folds.write(ctx, field, writer, base, since, through);
  }

  /**
   * Write the writer's cursor at `base` for the records `since..through` (`sequencer.fold`): from
   * its cursor when it continues, folding only the records past it, else from canonical at `base`
   * into a space of its own, the old cursor's space handed to the field's collection
   * (`foldSpaces`), so a replacement writes one row whatever the old cursor holds. Only the pages
   * the fold changed are written: a text's roots and tracks, or any other kind's tops and lists.
   * Nothing is written for a field that holds no version, whose deleted row's pass collected it
   * under a record its device has yet to release (a resent receipt). It reads no head ({@link Meets}).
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
    const db = ctx.db;
    const tops = new Tops(db, field);
    const ancestry = new Ancestry(db);
    if (through < since || (await ancestry.of(writer)).length > 0) return;
    const version = await tops.version(base);
    if (version === null) return;
    const fold = new Folds(db, field, tops, ancestry);
    const old = await fold.#row(writer);
    const kind = version.roots === undefined ? (old?.kind ?? (await tops.kind())) : undefined;
    if (version.roots === undefined && kind === undefined) return;
    const {
      base: standing,
      cursor,
      folds,
      pin,
      stand,
    } = await fold.resume(writer, base, { since, counter: through + 1 }, []);
    const kept = cursor === undefined ? null : old;
    if (kept === null && old !== null) {
      await db.insert("foldSpaces", { field, space: old.space });
      await db.delete(old._id);
      await Sweeps.wake(ctx, field, await new Floors(db).of(field));
    }
    const empty = new ArrayBuffer(0);
    const id =
      kept?._id ??
      (await db.insert("folds", {
        field,
        writer: writer.hex,
        space: "",
        base: standing,
        since,
        through,
        folded: 0,
        pin,
        roots: empty,
        tracks: empty,
      }));
    const space = kept?.space ?? `fold:${id}`;
    let held: { roots: ArrayBuffer; tracks: ArrayBuffer; rich?: true; kind?: Kind };
    if (kind === undefined) {
      const branch = new Branch(db, field, space, tops, ancestry);
      held = await Folds.#text(branch, writer, standing, folds, cursor, stand, through);
    } else {
      const composite = new Composite(db, field, kind, tops, ancestry);
      const fold = await composite.write(writer, standing, folds, stand, cursor, space, through);
      held = { roots: Bytes.buffer(fold.tops), tracks: Bytes.buffer(fold.lists), kind };
    }
    await db.replace(id, {
      field,
      writer: writer.hex,
      space,
      base: standing,
      since,
      through,
      folded: (cursor?.folded ?? 0) + folds.length,
      pin,
      ...held,
    });
  }

  /** A text's fold: its roots and the writer's overrides and marks. */
  static async #text(
    this: void,
    branch: Branch<MutationCtx["db"]>,
    writer: Writer,
    standing: number,
    folds: readonly Folded[],
    cursor: Cursor | undefined,
    stand: number | undefined,
    through: number,
  ): Promise<{ roots: ArrayBuffer; tracks: ArrayBuffer; rich?: true }> {
    const { descent } = await branch.branch(writer, standing, folds, cursor, stand);
    const store = descent.store;
    store.stamp(FOLD + through);
    const roots = await descent.run((text) => text.persist(store, new Hashes()));
    const text = descent.text;
    await store.flush();
    return {
      roots: Bytes.buffer(encodeRoots(roots)),
      tracks: Tracks.encode({ overrides: text.overrides.of(writer), marks: text.marks.of(writer) }),
      ...(text.rich === undefined ? {} : { rich: true }),
    };
  }
}
