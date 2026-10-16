import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Writer } from "../../sequence/id";
import { decodeEdits } from "../../sequence/op";
import { scalars } from "../../sequence/text/delta";
import type { Kind } from "../../sequence/schema";
import { Meter } from "../meter";
import type { Doc, Id, MutationCtx } from "../server";
import type { Based } from "./answers";
import { Bytes } from "./bytes";
import type { Head, Placing, Row } from "./fields";
import { Floors } from "./floors";
import { Pins } from "./pins";
import { Place } from "./place";
import { Placer } from "./placer";
import { Rendered } from "./rendered";
import { Texts } from "./texts";
import { Rope } from "./rope";
import { Search } from "./search";
import { Splices } from "./splices";
import { Placements } from "./placements";
import { Release } from "./release";
import { Bases } from "./versions";
import { Writes } from "./writes";

/**
 * What a batch's placement leaves: the oldest base the field keeps, whether the placement wrote a
 * new one, the seq it reaches and the value it renders there, and what changed in its head row.
 */
interface Placed {
  oldest: number;
  rolled: boolean;
  seq: number;
  /** The value it renders there, when a search needs it. */
  value: Value | undefined;
  patch: Partial<Head>;
}

/**
 * A record a batch places, and the queue entry it leaves: a replica's, whose row stays, since its
 * replica's later pushes fold on it until its device holds its entry canonical; a hosted write's
 * has neither.
 */
interface Waiting {
  readonly record: Placing;
  readonly entry?: Id<"queue">;
}

/**
 * One batch of a field's sequencer chain: place the queued records `ids` at the head, in arrival
 * order, each merged on its writer's branch, then write once for the batch one log page, the
 * field's own state (a text's pages and copy span, any other kind's base when one is due) and the
 * head row. It reads the queue only by those ids, so it meets no push. A record an earlier attempt
 * already placed has left the queue and is skipped, and one past what the transaction can still
 * place stays queued for the next batch.
 */
export class Batch {
  constructor(private readonly ctx: MutationCtx) {}

  async place(field: string, ids: readonly Id<"queue">[]): Promise<void> {
    const ctx = this.ctx;
    const entries = (await Promise.all(ids.map((id) => ctx.db.get(id)))).filter(
      (entry): entry is Doc<"queue"> => entry !== null,
    );
    if (entries.length === 0) return;
    const writes = new Writes(ctx.db);
    const [doc, records] = await Promise.all([
      writes.row(field),
      Promise.all(entries.map((entry) => ctx.db.get(entry.record))),
    ]);
    if (doc === null) return await this.#absent(entries, records);
    const waiting = entries.map((entry, at) => {
      const record = records[at];
      if (record === undefined || record === null)
        throw new EmbeddedInvariantError("sequencer: a queued record");
      return { record, entry: entry._id };
    });
    if (Batch.text(doc)) await new Place(ctx).batch(doc, waiting);
    else await this.#write(writes, doc, waiting, true);
    const meter = new Meter(ctx);
    const release = new Release(ctx.db);
    for (const [at, { record }] of waiting.entries()) {
      const released = entries[at]?.released;
      if (released !== undefined) await release.run(record.hex, released, meter);
    }
  }

  /**
   * Place a hosted write's `record` at the head in its mutation's own transaction (AGENTS.md
   * "Fields", Hosted), with no queue entry or record row. It collects below the floor only when it
   * writes a new base of the copy, so every other hosted write reads and writes only what moves
   * the field's value (its head row, tree and rendered value) and its own admission row: nothing a
   * push, a pin or a batch's collection writes.
   */
  async hosted(field: string, record: Placing): Promise<void> {
    const writes = new Writes(this.ctx.db);
    const doc = await writes.row(field);
    if (doc === null) throw new EmbeddedInvariantError("sequencer: a hosted write of no field");
    if (Batch.text(doc)) await new Place(this.ctx).hosted(doc, record);
    else await this.#write(writes, doc, [{ record }], false);
  }

  /**
   * A hosted write of a text, compiled against `read`, the head as it renders, and placed in one
   * step on the head (`Place.compiled`): the scalars it minted, or nothing when it changes nothing.
   */
  async compiled(
    field: string,
    writer: Writer,
    counter: number,
    clock: number,
    read: Based,
    written: Value,
  ): Promise<number | undefined> {
    const doc = await new Writes(this.ctx.db).row(field);
    if (doc === null) throw new EmbeddedInvariantError("sequencer: a hosted write of no field");
    return await new Place(this.ctx).compiled(doc, writer, counter, clock, read, written);
  }

  /** Whether the field is a text, which the v2 engine places (`Place`). */
  static text(this: void, doc: Head): boolean {
    return Texts.of(doc.kind) !== undefined;
  }

  async #write(writes: Writes, doc: Head, waiting: readonly Waiting[], collect: boolean) {
    const ctx = this.ctx;
    const meter = new Meter(ctx);
    const rope = await Rope.open(ctx.db, doc.field);
    const kind: Kind | undefined = doc.kind;
    if (kind === undefined) throw new EmbeddedInvariantError("sequencer: a state with no kind");
    const kept = await new Floors(ctx.db).of(doc.field);
    const placed = await this.#state(doc, kept, kind, rope, waiting, meter);
    const log =
      collect || placed.rolled ? await this.#collect(writes, doc, kept, placed.oldest, meter) : {};
    await ctx.db.patch(doc._id, { ...placed.patch, ...log });
    await rope.write(placed.seq);
    if (doc.search !== undefined) {
      const text = placed.value === undefined ? undefined : Batch.#searched(placed.value);
      if (text === undefined)
        throw new EmbeddedInvariantError("sequencer: a searched field's text");
      await new Search(ctx).write(doc.search, text);
    }
  }

  /**
   * Raise the floor toward `oldest`, the oldest base the field keeps, and collect what falls below
   * it. No queued record's branch may start below the log, nor any record a device may still push:
   * the floor stops at the oldest base a queued record still needs (its own, or its writer's
   * pending records' its push read), at the seq a snapshot open on the field reads canonical of,
   * and at the lowest pin a replica holds (`Pins`), under which no record of its device stands.
   * Only a floor that would move asks, and only below where it would move to, so the reads meet no
   * push but one standing that far behind.
   */
  async #collect(
    writes: Writes,
    doc: Head,
    kept: number,
    oldest: number,
    meter: Meter,
  ): Promise<Partial<Head>> {
    const ctx = this.ctx;
    const field = doc.field;
    const kind: Kind | undefined = doc.kind;
    let floor = Math.max(kept, Math.min(oldest, doc.pinned ?? Infinity));
    if (floor > kept) {
      // The queue is read below where the pins let the floor go, as `Retention.floor` reads it.
      floor = Math.max(
        kept,
        Math.min(floor, (await new Pins(ctx.db).lowest(field, floor)) ?? floor),
      );
      const needed =
        floor > kept
          ? await ctx.db
              .query("queue")
              .withIndex("by_field_and_needs", (q) => q.eq("field", field).lt("needs", floor))
              .first()
          : null;
      floor = Math.max(kept, Math.min(floor, needed?.needs ?? floor));
    }
    if (kind === undefined) throw new EmbeddedInvariantError("sequencer: a state with no kind");
    // A kind other than text builds canonical(floor) from the newest base at or below it and the
    // log past that base: the base the floor stands on is kept, and the log from it.
    const bases = new Bases(ctx.db, field, kind);
    const held = await bases.newest(floor);
    if (held === undefined) throw new EmbeddedInvariantError("sequencer: no base below the floor");
    floor = held;
    await bases.sweep(floor, meter);
    const log = await writes.drop(doc, floor, meter);
    await Placements.sweep(ctx.db, field, floor, meter);
    return log;
  }

  /**
   * The queue of a field no head stands for: only a Head's empty entries, for a field its record
   * wrote that its run neither started nor read, which no device can be fed, so they leave.
   */
  async #absent(
    waiting: readonly Doc<"queue">[],
    records: readonly (Doc<"records"> | null)[],
  ): Promise<void> {
    if (
      records.some((record) => record === null || decodeEdits(Bytes.of(record.changes)).length > 0)
    )
      throw new EmbeddedInvariantError("sequencer: a queue for no field");
    for (const [at, entry] of waiting.entries()) {
      await this.ctx.db.delete(entry._id);
      const record = records[at];
      if (record !== null && record !== undefined) await this.ctx.db.delete(record._id);
    }
  }

  /** Place each record whose meter allows, deleting its queue entry, and record where it went. */
  async #each(
    waiting: readonly Waiting[],
    meter: Meter,
    place: (record: Placing) => Promise<Row>,
  ): Promise<Row[]> {
    const appended: Row[] = [];
    const placed: { hex: string; counter: number; seq: number; base: number }[] = [];
    for (const [at, { record, entry }] of waiting.entries()) {
      if (at > 0 && !(await meter.reserve(Meter.STEP))) break;
      const row = await place(record);
      appended.push(row);
      if (entry === undefined) continue;
      await this.ctx.db.delete(entry);
      placed.push({ hex: record.hex, counter: record.counter, seq: row.seq, base: record.base });
    }
    const field = waiting[0]?.record.field;
    if (field !== undefined) await Placements.write(this.ctx.db, field, placed);
    return appended;
  }

  async #state(
    doc: Head,
    floor: number,
    kind: Kind,
    rope: Rope,
    waiting: readonly Waiting[],
    meter: Meter,
  ): Promise<Placed> {
    const ctx = this.ctx;
    const field = doc.field;
    const state = doc.state;
    if (state === undefined) throw new EmbeddedInvariantError("sequencer: a field with no base");
    const bases = new Bases(ctx.db, field, kind);
    const head = await bases.state(doc.seq);
    if (head === undefined) throw new EmbeddedInvariantError("sequencer: the head's state");
    const before = Rendered.encode(head.render([]));
    const placer = new Placer(doc, floor, bases, head);
    const appended = await this.#each(waiting, meter, (record) => placer.place(record));
    const { seq, last, prior, fixed } = placer;
    await ctx.db.insert("logPages", { field, first: doc.seq + 1, last: seq, rows: appended });
    let weight = state.weight + placer.weight;
    let kept = state.bases;
    if (weight >= Math.max(kept.at(-1)?.bytes ?? 0, LIMITS.copyRebase)) {
      kept = [...kept, { seq, bytes: await bases.write(seq, head) }].slice(-2);
      weight = 0;
    }
    const value = head.render([]);
    if ((await rope.count()) !== scalars(before))
      throw new EmbeddedInvariantError("sequencer: a rendered value apart from its head");
    await rope.apply(Splices.of(before, Rendered.encode(value)));
    return {
      oldest: kept[0]?.seq ?? 0,
      rolled: kept !== state.bases,
      seq,
      value,
      patch: { seq, last, prior, state: { weight, bases: kept, fixed } },
    };
  }

  /** The text a searched field renders: a text's, or a text with marks' as `{ text, marks }`. */
  static #searched(this: void, value: Value): string | undefined {
    if (typeof value === "string") return value;
    if (typeof value !== "object" || value === null || Array.isArray(value)) return undefined;
    const text = "text" in value ? value.text : undefined;
    return typeof text === "string" ? text : undefined;
  }
}
