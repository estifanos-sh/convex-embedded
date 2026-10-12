import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Meter } from "../meter";
import type { Doc, Id, MutationCtx } from "../server";
import { Fields, type Row } from "./fields";
import { Sequencer } from "./sequencer";
import { Spans } from "./spans";
import { Writes } from "./writes";

/**
 * One batch of a field's sequencer chain: place the queued records `ids` at the head, in arrival
 * order, each merged on its writer's branch, one tree, then the pages, one log page, the copy's
 * span and the head row written once for the batch. It reads the queue only by those ids, so it
 * meets no push. A record an earlier attempt already placed has left the queue and is skipped,
 * and one past what the transaction can still place stays queued for the next batch.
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
    const doc = await writes.row(field);
    if (doc === null || doc.spans === undefined)
      throw new EmbeddedInvariantError("sequencer: a queue for no field");
    const tree = writes.tree(doc.field, doc.top, doc.count, doc.head);
    const sequencer = new Sequencer(ctx.db, doc, tree);
    const appended: Row[] = [];
    const records = await Promise.all(waiting.map((entry) => ctx.db.get(entry.record)));
    for (const [at, entry] of waiting.entries()) {
      if (at > 0 && !(await meter.reserve(Meter.STEP))) break;
      const record = records[at];
      if (record === undefined || record === null)
        throw new EmbeddedInvariantError("sequencer: a queued record");
      appended.push(Fields.row(await sequencer.place(record)));
      await ctx.db.delete(entry._id);
    }
    const { seq, last, prior, clock, delta } = sequencer;
    await ctx.db.insert("logPages", { field, first: doc.seq + 1, last: seq, rows: appended });
    const pages = await writes.pages(doc, tree);
    const spans = new Spans(ctx.db, field);
    const state = doc.spans;
    const weight = state.weight + (await spans.append(state.batches, doc.seq, seq, delta));
    let bases = state.bases;
    if (weight >= Math.max(tree.count, LIMITS.copyRebase)) {
      const text = await spans.text(seq);
      if (text === undefined) throw new EmbeddedInvariantError("sequencer: the head's text");
      await spans.base(seq, state.batches + 1, text);
      bases = [...bases, { seq, batch: state.batches + 1 }].slice(-2);
    }
    const oldest = bases[0] ?? { seq: 0, batch: 0 };
    await spans.sweep(oldest.batch, oldest.seq, meter);
    // No queued record's branch may start below the log: the floor stops at the oldest base any
    // still needs (its own, or its writer's pending records' its push read). Only a floor that
    // would move asks, and only below where it would move to, so the read meets no push but one
    // standing that far behind.
    let floor = Math.max(doc.floor, Math.min(oldest.seq, doc.pinned ?? Infinity));
    if (floor > doc.floor) {
      const needed = await ctx.db
        .query("queue")
        .withIndex("by_field_and_needs", (q) => q.eq("field", field).lt("needs", floor))
        .first();
      if (needed !== null) floor = Math.max(doc.floor, needed.needs);
    }
    const log = await writes.drop(doc, floor, meter);
    await ctx.db.patch(doc._id, {
      ...pages,
      ...log,
      seq,
      last,
      prior,
      clock,
      spans: {
        batches: state.batches + 1,
        weight: bases === state.bases ? weight : 0,
        bases,
      },
    });
  }
}
