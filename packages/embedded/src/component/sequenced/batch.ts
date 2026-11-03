import { ConvexError, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Writer } from "../../sequence/id";
import { decodeEdits, type Failure } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import type { Page } from "../../sequence/v2/store";
import { Meter } from "../meter";
import type { Doc, Id, MutationCtx } from "../server";
import type { Based } from "./answers";
import { Bytes } from "./bytes";
import type { Fresh, Head, Placing } from "./fields";
import { Composite } from "./composite";
import { Place } from "./place";
import { Texts } from "./texts";
import { Release } from "./release";
import type { Handles } from "./handles";
import { Writes } from "./writes";
import type { Seeded } from "../../../../../docs/spec/fields/base.yaml";
import type { First } from "../../../../../docs/spec/storage/component/versions.md";
import type { Write } from "../../../../../docs/spec/fields/hosted.yaml";
import type { Unplaceable } from "../../../../../docs/spec/fields/merge.yaml";

/**
 * One batch of a field's sequencer chain: place the queued records `ids` at the head, in arrival
 * order, each merged on its writer's branch, then write once for the batch one log page, the
 * field's own state (a text's pages and copy span, any other kind's base when one is due) and the
 * head row. It reads the queue only by those ids, so it meets no push. A record an earlier attempt
 * already placed has left the queue and is skipped, and one past what the transaction can still
 * place stays queued for the next batch.
 */
export class Batch {
  constructor(
    private readonly ctx: MutationCtx,
    private readonly handles: Handles | undefined,
  ) {}

  async place(field: string, ids: readonly Id<"queue">[]): Promise<void> {
    await this.#place(field, ids, undefined);
  }

  /**
   * Refuse the queued record `id`, whose batch of one failed, throwing `data` when it threw a
   * `ConvexError` (`Driver`): placed as a Head of its Head writer that writes nothing and names
   * the failure ({@link Unplaceable}), as one whose placement alone crosses a Convex limit
   * is, so it leaves the queue, its device archives it `EMBEDDED_REJECTED`, and the field's value
   * is what it was.
   */
  async refuse(field: string, id: Id<"queue">, data: Value | undefined): Promise<void> {
    await this.#place(field, [id], { kind: "rejected", data });
  }

  async #place(
    field: string,
    ids: readonly Id<"queue">[],
    refused: Failure | undefined,
  ): Promise<void> {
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
      return { record, entry: entry._id, refused };
    });
    if (Batch.text(doc)) await new Place(ctx, this.handles).batch(doc, waiting);
    else await Composite.place(ctx, doc, Batch.#kind(doc), waiting, false);
    const meter = new Meter(ctx, Meter.LINE);
    const release = new Release(ctx.db);
    for (const [at, { record }] of waiting.entries()) {
      const released = entries[at]?.released;
      if (released === undefined) continue;
      const rest = await release.run(record.hex, released, meter);
      if (rest !== undefined) await Release.hand(ctx, record.hex, { from: rest, to: released.to });
    }
  }

  /**
   * Place `record`, the write of a field its push starts at `doc`, in the push's transaction, as a
   * batch of its own would, with no queue entry ({@link Seeded}, {@link First}). A push without
   * the room a placement step keeps back is refused `limitExceeded`, as any record past a limit,
   * so the placement never refuses the write for room the push spent: a fresh field's placement
   * loads nothing past that.
   */
  async start(doc: Fresh, record: Placing): Promise<void> {
    const message = await new Meter(this.ctx).shortfall(Batch.#step);
    if (message !== undefined)
      throw new ConvexError({ code: "EMBEDDED_INADMISSIBLE", refusal: "limitExceeded", message });
    if (Batch.text(doc)) await new Place(this.ctx, this.handles).batch(doc, [{ record }]);
    else await Composite.place(this.ctx, doc, Batch.#kind(doc), [{ record }], false);
  }

  static readonly #step = Meter.plus(Meter.STEP, {
    databaseQueries: 1,
    documentsRead: 1,
    documentsWritten: 1,
    bytesRead: LIMITS.documentBytes,
    bytesWritten: LIMITS.documentBytes,
  });

  /**
   * Place a hosted write's `record` at the head in its mutation's own transaction ({@link Write}),
   * with no queue entry or record row. It collects below the floor only when it writes a new base
   * of the copy, so every other hosted write reads and writes only what moves the field's value
   * (its head row, tree and rendered value) and its own admission row: nothing a push, a pin or a
   * batch's collection writes. Answers the placements a signal ran again.
   */
  async hosted(
    doc: Head | Fresh,
    record: Placing,
    pages?: ReadonlyMap<string, Page>,
  ): Promise<number> {
    if (Batch.text(doc)) return await new Place(this.ctx, this.handles).hosted(doc, record);
    return await Composite.place(this.ctx, doc, Batch.#kind(doc), [{ record }], true, pages);
  }

  /**
   * A hosted write of a text, compiled against `read`, the head as it renders, and placed in one
   * step on the head (`Place.compiled`): the scalars it minted, or nothing when it changes nothing.
   */
  async compiled(
    doc: Head | Fresh,
    writer: Writer,
    counter: number,
    clock: number,
    read: Based,
    written: Value,
  ): Promise<number | undefined> {
    return await new Place(this.ctx, this.handles).compiled(
      doc,
      writer,
      counter,
      clock,
      read,
      written,
    );
  }

  /** Whether the field is a text, which the v2 engine places (`Place`). */
  static text(this: void, doc: Head | Fresh): boolean {
    return Texts.of(doc.kind) !== undefined;
  }

  static #kind(this: void, doc: Head | Fresh): Kind {
    const kind: Kind | undefined = doc.kind;
    if (kind === undefined) throw new EmbeddedInvariantError("sequencer: a field with no kind");
    return kind;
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
}
