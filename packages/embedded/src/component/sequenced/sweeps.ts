import { internal } from "../_generated/api";
import { Meter } from "../meter";
import { Slice } from "../slice";
import type { Id, MutationCtx } from "../server";
import { Floors } from "./floors";
import type { Settle, Swept } from "../../../../../docs/spec/fields/floor.yaml";
import type { Instead } from "../../../../../docs/spec/fields/detached.yaml";
import type { First } from "../../../../../docs/spec/storage/component/versions.md";
import type { Placed } from "../../../../../docs/spec/storage/component/records.md";

type Ranged = "versions" | "logPages";

/**
 * Each field's one sweep ({@link Settle}): the metered slices that collect what falls below
 * its floor, never in a batch. A floor move hands it to a chain unless one owns the field (its
 * `sweeps` row, standing from its scheduling through its last slice), which, once it has
 * collected below the floor it was handed, reads the floor again and carries on below one moved
 * since. So no two slices of a field run at once, and a floor move writes nothing a slice reads
 * but the floor its last slice reads: a slice reads version 0 and the floor's value, never the
 * versions a move deletes. A batch or a push hands the floor it moved over in a job of its own
 * (`wake`), so neither reads the `sweeps` row a slice deletes; a floor pass reads it in its own
 * transaction and so meets a slice that ends its chain. Every field one transaction owes goes to
 * one chain ({@link Swept}).
 */
export class Sweeps {
  readonly #owed: string[] = [];
  #work = 0;

  constructor(private readonly ctx: MutationCtx) {}

  /** Have `field` collected below `floor` by a job of its own (`sequencer.owe`). */
  static async wake(this: void, ctx: MutationCtx, field: string, floor: number): Promise<void> {
    await ctx.scheduler.runAfter(0, internal.sequencer.owe, { field, floor });
  }

  /** Have `field` collected below `floor`, which its caller just moved it to, once {@link hand} runs. */
  async owe(field: string, floor: number): Promise<void> {
    if ((await this.#row(field)) !== null) return;
    await this.ctx.db.insert("sweeps", { field, floor });
    this.#owed.push(field);
  }

  /** Start the chain sweeping every field {@link owe} took. */
  async hand(): Promise<void> {
    if (this.#owed.length === 0) return;
    await this.ctx.scheduler.runAfter(0, internal.sequencer.collect, { fields: [...this.#owed] });
    this.#owed.length = 0;
  }

  /** One slice of the chain sweeping `fields` in order ({@link Swept}). */
  async step(fields: readonly string[]): Promise<void> {
    const ctx = this.ctx;
    const meter = new Meter(ctx, Meter.LINE);
    for (const [at, field] of fields.entries()) {
      const row = await this.#row(field);
      if (row === null) continue;
      let floor = row.floor;
      for (;;) {
        if (await this.collect(field, floor, meter)) {
          if (floor > row.floor) await ctx.db.patch(row._id, { floor });
          await ctx.scheduler.runAfter(0, internal.sequencer.collect, {
            fields: fields.slice(at),
          });
          return;
        }
        const moved = await new Floors(ctx.db).of(field);
        if (moved <= floor) break;
        floor = moved;
      }
      await ctx.db.delete(row._id);
      this.#spent(1);
    }
  }

  async #row(field: string) {
    return await this.ctx.db
      .query("sweeps")
      .withIndex("by_field", (q) => q.eq("field", field))
      .unique();
  }

  async #room(meter: Meter): Promise<number> {
    const work = Math.floor((Slice.WORK - this.#work) / Slice.ROW);
    return Math.max(0, Math.min(await meter.room(Number.POSITIVE_INFINITY), work));
  }

  #spent(rows: number): void {
    this.#work += rows * Slice.ROW;
  }

  /**
   * Collect what falls below the version `floor` stands on, as much as `meter` and work allow:
   * the page rows retired at or below it, named by their retirement entries, then the versions,
   * log pages and placements below it, each writer's newest placement taken marked
   * ({@link Placed}), then the fold cursors standing below the floor. It reads no head, pin or
   * queue, so no placement meets it, and a push only by reading a placement it takes. Answers
   * whether any remains, for the next slice:
   * none of a field holding no version 0 ({@link Instead}).
   */
  async collect(field: string, floor: number, meter: Meter): Promise<boolean> {
    const db = this.ctx.db;
    const first = await db
      .query("versions")
      .withIndex("by_field_and_seq", (q) => q.eq("field", field).eq("seq", 0))
      .first();
    if (first === null) return false;
    for (;;) {
      const entry = await db
        .query("pageRetirements")
        .withIndex("by_field_and_retiredAt", (q) => q.eq("field", field).lte("retiredAt", floor))
        .first();
      if (entry === null) break;
      let taken = 0;
      while (taken < entry.pages.length) {
        const room = (await this.#room(meter)) - 1;
        if (room < 1) break;
        const pages = entry.pages.slice(taken, taken + room);
        for (const id of pages) await db.delete(id);
        this.#spent(pages.length);
        taken += pages.length;
      }
      if (taken < entry.pages.length) {
        if (taken > 0) await db.patch(entry._id, { pages: entry.pages.slice(taken) });
        return true;
      }
      await db.delete(entry._id);
      this.#spent(1);
    }
    for (const range of this.#swept(field, floor))
      for (;;) {
        const room = await this.#room(meter);
        if (room === 0) return true;
        const rows = await range(room);
        for (const row of rows) await db.delete(row._id);
        this.#spent(rows.length);
        if (rows.length < room) break;
      }
    for (;;) {
      const room = Math.floor((await this.#room(meter)) / 2);
      if (room === 0) return true;
      const placed = await db
        .query("placements")
        .withIndex("by_field_and_seq", (q) => q.eq("field", field).lt("seq", floor))
        .take(room);
      const newest = new Map<string, number>();
      for (const row of placed) {
        await db.delete(row._id);
        newest.set(row.hex, Math.max(newest.get(row.hex) ?? row.counter, row.counter));
      }
      for (const [hex, counter] of newest) await this.#mark(field, hex, counter);
      this.#spent(placed.length + newest.size);
      if (placed.length < room) break;
    }
    return await this.#spaces(field, floor, meter);
  }

  /** {@link Placed} */
  async #mark(field: string, hex: string, counter: number): Promise<void> {
    const db = this.ctx.db;
    const held = await db
      .query("swept")
      .withIndex("by_field_and_hex_and_counter", (q) => q.eq("field", field).eq("hex", hex))
      .unique();
    if (held === null) await db.insert("swept", { field, hex, counter });
    else if (held.counter < counter) await db.patch(held._id, { counter });
  }

  /**
   * The ranges of versions but version 0 ({@link First}) and log pages below `kept`, the version
   * the floor stands on.
   */
  #swept(
    field: string,
    kept: number,
  ): ((take: number) => Promise<readonly { _id: Id<Ranged> }[]>)[] {
    const db = this.ctx.db;
    return [
      (take) =>
        db
          .query("versions")
          .withIndex("by_field_and_seq", (q) => q.eq("field", field).gt("seq", 0).lt("seq", kept))
          .take(take),
      (take) =>
        db
          .query("logPages")
          .withIndex("by_field_and_last", (q) => q.eq("field", field).lte("last", kept))
          .take(take),
    ];
  }

  /**
   * Delete the spaces replaced fold cursors left (`foldSpaces`) and the cursors standing below
   * `floor` past version 0, which no record of their writer reads again, as many rows as `meter` leaves room for:
   * a cursor is replaced first, so no cursor names a space partly deleted, then a space's pages
   * and its row last, so a slice the meter cuts finds it again. Answers whether any remains.
   */
  async #spaces(field: string, floor: number, meter: Meter): Promise<boolean> {
    const db = this.ctx.db;
    for (;;) {
      const row = await db
        .query("foldSpaces")
        .withIndex("by_field", (q) => q.eq("field", field))
        .first();
      if (row === null) {
        const cursor = await db
          .query("folds")
          .withIndex("by_field_and_base", (q) =>
            q.eq("field", field).gt("base", 0).lt("base", floor),
          )
          .first();
        if (cursor === null) return false;
        if ((await this.#room(meter)) < 2) return true;
        await db.insert("foldSpaces", { field, space: cursor.space });
        await db.delete(cursor._id);
        this.#spent(2);
        continue;
      }
      for (const table of ["orderPages", "viewPages"] as const)
        for (;;) {
          const room = await this.#room(meter);
          if (room === 0) return true;
          const pages = await db
            .query(table)
            .withIndex("by_field_and_space_and_position_and_from", (q) =>
              q.eq("field", field).eq("space", row.space),
            )
            .take(room);
          for (const page of pages) await db.delete(page._id);
          this.#spent(pages.length);
          if (pages.length < room) break;
        }
      if ((await this.#room(meter)) === 0) return true;
      await db.delete(row._id);
      this.#spent(1);
    }
  }
}
