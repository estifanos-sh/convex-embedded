import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { decodeEdits } from "../../sequence/op";
import { scalars } from "../../sequence/text/delta";
import type { Kind } from "../../sequence/schema";
import { Meter } from "../meter";
import type { Doc, Id, MutationCtx } from "../server";
import { Bytes } from "./bytes";
import { Copy } from "./copy";
import { Fields, type Head, type Row } from "./fields";
import { Pins } from "./pins";
import { Placer } from "./placer";
import { Rendered } from "./rendered";
import { Rope } from "./rope";
import { Search } from "./search";
import { Sequencer } from "./sequencer";
import { Spans } from "./spans";
import { Splices } from "./splices";
import { Placements } from "./placements";
import { Bases } from "./versions";
import { Writes } from "./writes";

/**
 * What a batch's placement leaves: the oldest base the field keeps, the seq it reaches and the
 * value it renders there, and what changed in its head row.
 */
interface Placed {
  oldest: number;
  seq: number;
  /** The value it renders there, when a search needs it. */
  value: Value | undefined;
  patch: Partial<Head>;
}

/** A replica writer's namespace byte (§2.1). */
const REPLICA = 0x01;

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
    const meter = new Meter(ctx);
    const waiting = (await Promise.all(ids.map((id) => ctx.db.get(id)))).filter(
      (entry): entry is Doc<"queue"> => entry !== null,
    );
    if (waiting.length === 0) return;
    const writes = new Writes(ctx.db);
    const [doc, records] = await Promise.all([
      writes.row(field),
      Promise.all(waiting.map((entry) => ctx.db.get(entry.record))),
    ]);
    if (doc === null) return await this.#absent(waiting, records);
    const rope = await Rope.open(ctx.db, field);
    const kind: Kind | undefined = doc.kind;
    const placed =
      kind === undefined || kind.kind === "text"
        ? await this.#text(doc, rope, writes, waiting, records, meter)
        : await this.#state(doc, kind, rope, waiting, records, meter);
    // No queued record's branch may start below the log, nor any record a device may still push:
    // the floor stops at the oldest base a queued record still needs (its own, or its writer's
    // pending records' its push read), at the seq a snapshot open on the field reads canonical of,
    // and at the lowest pin a replica holds (`Pins`), under which no record of its device stands.
    // Only a floor that would move asks, and only below where it would move to, so the reads meet
    // no push but one standing that far behind.
    let floor = Math.max(doc.floor, Math.min(placed.oldest, doc.pinned ?? Infinity));
    if (floor > doc.floor) {
      const [needed, pinned] = await Promise.all([
        ctx.db
          .query("queue")
          .withIndex("by_field_and_needs", (q) => q.eq("field", field).lt("needs", floor))
          .first(),
        new Pins(ctx.db).lowest(field, floor),
      ]);
      floor = Math.max(doc.floor, Math.min(floor, needed?.needs ?? floor, pinned ?? floor));
    }
    if (kind === undefined || kind.kind === "text") {
      // canonical(S) for every S from the floor up starts at the newest base of the copy at or
      // below the floor: it is kept, with the spans past it.
      const held = await new Copy(ctx.db, field).under(floor);
      if (held === undefined)
        throw new EmbeddedInvariantError("sequencer: no copy below the floor");
      await new Spans(ctx.db, field).sweep(held.batch, held.seq, meter);
    } else {
      // A kind other than text builds canonical(floor) from the newest base at or below it and
      // the log past that base: the base the floor stands on is kept, and the log from it.
      const bases = new Bases(ctx.db, field, kind);
      const held = await bases.newest(floor);
      if (held === undefined)
        throw new EmbeddedInvariantError("sequencer: no base below the floor");
      floor = held;
      await bases.sweep(floor, meter);
    }
    const log = await writes.drop(doc, floor, meter);
    await Placements.sweep(ctx.db, field, floor, meter);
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
    waiting: readonly Doc<"queue">[],
    records: readonly (Doc<"records"> | null)[],
    meter: Meter,
    place: (record: Doc<"records">) => Promise<Row>,
  ): Promise<Row[]> {
    const appended: Row[] = [];
    const placed: { hex: string; counter: number; seq: number; base: number }[] = [];
    for (const [at, entry] of waiting.entries()) {
      if (at > 0 && !(await meter.reserve(Meter.STEP))) break;
      const record = records[at];
      if (record === undefined || record === null)
        throw new EmbeddedInvariantError("sequencer: a queued record");
      const row = await place(record);
      appended.push(row);
      await this.ctx.db.delete(entry._id);
      if (Batch.#pending(record))
        placed.push({ hex: record.hex, counter: record.counter, seq: row.seq, base: record.base });
      else await this.ctx.db.delete(record._id);
    }
    const field = records[0]?.field;
    if (field !== undefined) await Placements.write(this.ctx.db, field, placed);
    return appended;
  }

  /**
   * Whether a placed record is still read: only a replica's (namespace `0x01`, §2.1), merged or
   * Head, which its replica's later pushes fold on until its device holds its entry canonical. A
   * hosted writer's is read only while queued.
   */
  static #pending(this: void, record: Doc<"records">): boolean {
    return Bytes.of(record.writer)[0] === REPLICA;
  }

  async #text(
    doc: Head,
    rope: Rope,
    writes: Writes,
    waiting: readonly Doc<"queue">[],
    records: readonly (Doc<"records"> | null)[],
    meter: Meter,
  ): Promise<Placed> {
    const ctx = this.ctx;
    const field = doc.field;
    const state = doc.spans;
    if (state === undefined) throw new EmbeddedInvariantError("sequencer: a text with no copy");
    const tree = writes.head(doc);
    const sequencer = new Sequencer(ctx.db, doc, tree);
    const appended = await this.#each(waiting, records, meter, async (record) =>
      Fields.row(await sequencer.place(record)),
    );
    const { seq, last, prior, delta } = sequencer;
    await ctx.db.insert("logPages", { field, first: doc.seq + 1, last: seq, rows: appended });
    const pages = await writes.pages(doc, tree);
    const spans = new Spans(ctx.db, field);
    const weight = state.weight + (await spans.append(state.batches, doc.seq, seq, delta));
    // Only a new base and a searched text's copy read the whole text, so only they read every
    // rendered node; a batch otherwise reads the paths its change takes.
    const due = weight >= Math.max(tree.count, LIMITS.copyRebase);
    if (due || doc.search !== undefined) await rope.load();
    await rope.apply(Splices.delta(delta));
    const text = due || doc.search !== undefined ? await rope.value() : undefined;
    let bases = state.bases;
    if (due && text !== undefined) {
      await spans.base(seq, state.batches + 1, text);
      bases = [...bases, { seq, batch: state.batches + 1 }].slice(-2);
    }
    return {
      oldest: bases[0]?.seq ?? 0,
      seq,
      value: text,
      patch: {
        ...pages,
        seq,
        last,
        prior,
        spans: {
          batches: state.batches + 1,
          weight: bases === state.bases ? weight : 0,
          bases,
        },
      },
    };
  }

  async #state(
    doc: Head,
    kind: Kind,
    rope: Rope,
    waiting: readonly Doc<"queue">[],
    records: readonly (Doc<"records"> | null)[],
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
    const placer = new Placer(doc, bases, head);
    const appended = await this.#each(waiting, records, meter, (record) => placer.place(record));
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
