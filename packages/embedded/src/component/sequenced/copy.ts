import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Delta } from "../../sequence/text/delta";
import { decodeEntry } from "../../sequence/op";
import { Push } from "../../sequence/text/push";
import type { Doc, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import { Log } from "./log";

/**
 * The sequencer's copy of a field's text, as immutable documents a push reads without conflicting
 * with the sequencer that writes past them: bases (the whole text after a batch), level-0 spans
 * (one batch's composed change, keyed by its index and the seqs it runs between), and level-L
 * spans composing `copySpan` consecutive level L−1 spans. canonical(S) is the newest base at or
 * below S, the cover of the whole batches past it (fewer than `copySpan` spans a level), and the
 * log rows of the batch S falls inside. Every range a push reads ends at a document that exists
 * before it.
 */
export class Copy {
  /** The canonical texts read so far, by seq: each from immutable documents, so read once. */
  readonly #texts = new Map<number, string | undefined>();

  constructor(
    protected readonly db: QueryCtx["db"],
    protected readonly field: string,
  ) {}

  /** The batches `[from, to)` as the fewest aligned spans, in order: `[level, index]`. */
  static cover(this: void, from: number, to: number): [number, number][] {
    const out: [number, number][] = [];
    let at = from;
    while (at < to) {
      let size = 1;
      let level = 0;
      while (at % (size * LIMITS.copySpan) === 0 && at + size * LIMITS.copySpan <= to) {
        size *= LIMITS.copySpan;
        level++;
      }
      out.push([level, at / size]);
      at += size;
    }
    return out;
  }

  /** The seq of the oldest base the copy keeps: the oldest canonical state it can answer. */
  async oldest(): Promise<number | undefined> {
    const first = await this.db
      .query("bases")
      .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", this.field))
      .first();
    return first?.seq;
  }

  /** The seq and batch of the newest base at or below `seq`: where canonical(seq) starts. */
  async under(seq: number): Promise<{ seq: number; batch: number } | undefined> {
    const part = await this.db
      .query("bases")
      .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", this.field).lte("seq", seq))
      .order("desc")
      .first();
    return part === null ? undefined : { seq: part.seq, batch: part.batch };
  }

  /** The newest base at or below `seq`, its parts read in the one range that finds it. */
  async #base(seq: number): Promise<{ seq: number; batch: number; text: string } | undefined> {
    const parts: Doc<"bases">[] = [];
    for await (const part of this.db
      .query("bases")
      .withIndex("by_field_and_seq_and_part", (q) => q.eq("field", this.field).lte("seq", seq))
      .order("desc")) {
      if (parts[0] !== undefined && part.seq !== parts[0].seq) break;
      parts.push(part);
    }
    const [newest] = parts;
    if (newest === undefined) return undefined;
    parts.reverse();
    return { seq: newest.seq, batch: newest.batch, text: parts.map((part) => part.text).join("") };
  }

  protected async span(level: number, index: number): Promise<Doc<"spans">> {
    const span = await this.db
      .query("spans")
      .withIndex("by_field_and_level_and_index", (q) =>
        q.eq("field", this.field).eq("level", level).eq("index", index),
      )
      .unique();
    if (span === null) throw new EmbeddedInvariantError("sequencer: a span the cover names");
    return span;
  }

  /** canonical(seq), or nothing once the bases at or below it are collected. */
  async text(seq: number): Promise<string | undefined> {
    if (!this.#texts.has(seq)) this.#texts.set(seq, await this.#text(seq));
    return this.#texts.get(seq);
  }

  async #text(seq: number): Promise<string | undefined> {
    const base = await this.#base(seq);
    if (base === undefined) return undefined;
    if (base.seq === seq) return base.text;
    const holding = await this.db
      .query("spans")
      .withIndex("by_field_and_level_and_to", (q) =>
        q.eq("field", this.field).eq("level", 0).gte("to", seq),
      )
      .first();
    if (holding === null) throw new EmbeddedInvariantError("sequencer: a seq past every batch");
    const end = holding.to === seq ? holding.index + 1 : holding.index;
    // A span holds its block's units from the block's start through its own, so a run of the
    // cover's units within one block is the window of the run's last: a document a run.
    const runs: { level: number; first: number; last: number }[] = [];
    for (const [level, index] of Copy.cover(base.batch, end)) {
      const run = runs.at(-1);
      if (
        run !== undefined &&
        run.level === level &&
        run.last + 1 === index &&
        Math.floor(index / LIMITS.copySpan) === Math.floor(run.last / LIMITS.copySpan)
      )
        run.last = index;
      else runs.push({ level, first: index, last: index });
    }
    const windows = await Promise.all(runs.map((run) => this.span(run.level, run.last)));
    let delta = new Delta();
    runs.forEach((run, at) => {
      const window = windows[at];
      const start = Math.floor(run.last / LIMITS.copySpan) * LIMITS.copySpan;
      for (let index = run.first; index <= run.last; index++) {
        const unit = window?.deltas[index - start];
        if (unit === undefined)
          throw new EmbeddedInvariantError("sequencer: a unit its window lacks");
        delta = delta.compose(Delta.decode(Bytes.of(unit)));
      }
    });
    // The batch holding `seq` is one log page.
    if (holding.to !== seq)
      for (const row of await new Log(this.db, this.field).range(holding.from, seq))
        for (const change of Push.changes(decodeEntry(row.entry).ops))
          delta = delta.compose(Delta.of(change));
    return delta.apply(base.text);
  }
}
