import { LIMITS } from "../../lib/limits";
import { Delta } from "../../sequence/text/delta";
import type { Meter } from "../meter";
import type { MutationCtx } from "../server";
import { Bytes } from "./bytes";
import { Copy } from "./copy";

/**
 * UTF-16 units of a base a document holds: a unit is at most three UTF-8 bytes, so a part stays
 * within three quarters of a document, whatever the text.
 */
const PART = LIMITS.documentBytes / 4;

/** The copy as the sequencer and the seed write it. */
export class Spans extends Copy {
  constructor(
    protected override readonly db: MutationCtx["db"],
    field: string,
  ) {
    super(db, field);
  }

  /** `text` in the parts a document holds, at least one, none splitting a surrogate pair. */
  static parts(this: void, text: string): string[] {
    const parts: string[] = [];
    let at = 0;
    while (parts.length === 0 || at < text.length) {
      let end = Math.min(at + PART, text.length);
      const code = text.charCodeAt(end - 1);
      if (end < text.length && code >= 0xd800 && code < 0xdc00) end--;
      parts.push(text.slice(at, end));
      at = end;
    }
    return parts;
  }

  /** Write `text` as the base after `batch` batches, at `seq`. */
  async base(seq: number, batch: number, text: string): Promise<void> {
    for (const [part, piece] of Spans.parts(text).entries())
      await this.db.insert("bases", { field: this.field, seq, batch, part, text: piece });
  }

  /**
   * Append batch `index`, from seq `from` to `to`, and compose every level it completes. A unit's
   * span holds its block's units from the block's start through its own, so it is written with
   * the window of the unit before it. Answers the bytes of the batch's own change.
   */
  async append(index: number, from: number, to: number, delta: Delta): Promise<number> {
    const encoded = delta.encode();
    await this.#unit(0, index, from, to, Bytes.buffer(encoded));
    const span = LIMITS.copySpan;
    for (let level = 1, size = span; (index + 1) % size === 0; level++, size *= span) {
      // The block just completed is the window of its last unit, start to end.
      const lower = await this.span(level - 1, (index + 1) / (size / span) - 1);
      let composed = new Delta();
      for (const unit of lower.deltas) composed = composed.compose(Delta.decode(Bytes.of(unit)));
      await this.#unit(
        level,
        (index + 1) / size - 1,
        lower.start,
        to,
        Bytes.buffer(composed.encode()),
      );
    }
    return encoded.length;
  }

  async #unit(
    level: number,
    index: number,
    from: number,
    to: number,
    delta: ArrayBuffer,
  ): Promise<void> {
    const before = index % LIMITS.copySpan === 0 ? undefined : await this.span(level, index - 1);
    await this.db.insert("spans", {
      field: this.field,
      level,
      index,
      from,
      to,
      start: before?.start ?? from,
      deltas: [...(before?.deltas ?? []), delta],
    });
  }

  /**
   * Delete the spans and base parts no kept base reaches (those below `batch` and `seq`), as many
   * as `meter` leaves room for.
   */
  async sweep(batch: number, seq: number, meter: Meter): Promise<number> {
    const db = this.db;
    const room = await meter.room(Number.POSITIVE_INFINITY);
    let left = room;
    for (let level = 0, size = 1; left > 0 && size <= batch; level++, size *= LIMITS.copySpan) {
      const dead = await db
        .query("spans")
        .withIndex("by_field_and_level_and_index", (q) =>
          q
            .eq("field", this.field)
            .eq("level", level)
            .lt("index", Math.floor(batch / size)),
        )
        .take(left);
      for (const span of dead) await db.delete(span._id);
      left -= dead.length;
    }
    if (left > 0)
      for (const part of await db
        .query("bases")
        .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", this.field).lt("seq", seq))
        .take(left)) {
        await db.delete(part._id);
        left--;
      }
    return room - left;
  }
}
