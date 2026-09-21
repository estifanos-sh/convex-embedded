import type { Infer } from "convex/values";

import type { mergeEffectValidator } from "../model";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { read as readTime } from "../time";
import { Cursor } from "./cursor";

type Field = Doc<"fields">;
type Effect = Doc<"effects">;
type MergeEffect = Infer<typeof mergeEffectValidator>;

/**
 * The newest applied effects carried on the pull result. Every subscriber's re-execution reads
 * the whole window, so it is sized for a replica a few keystrokes behind — the common case while
 * two editors type — and a replica further behind fetches its tail once instead.
 */
const RECENT_TAIL_EFFECTS = 8;
const RECENT_TAIL_BYTES = 16 * 1024;
/**
 * A window is carried only while the field is being edited. A replica behind on a field that has
 * been quiet this long caught up through an ordinary fetch long ago, so the window would only add
 * bytes to every subscriber's result — a list of documents carries every listed field.
 */
const RECENT_TAIL_ACTIVE_MS = 30_000;

export type RecentTail = {
  after: string | null;
  effects: Array<{ effectId: string; cursor: string; bytes: ArrayBuffer; hash: string }>;
};

/** A field's causal log: one row per applied effect, ordered by the commit that appended it. */
export class Effects<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** The cursor of an applied effect; the log holds nothing else past a page's start. */
  static cursor(this: void, effect: Effect): bigint {
    // A read never sees the placeholder: it resolves when the appending mutation commits, and a
    // read runs in another transaction.
    if (effect.state !== "applied" || typeof effect.appendCursor !== "bigint") {
      throw new Error("merge causal log contains an uncommitted effect.");
    }
    return effect.appendCursor;
  }

  static wire(this: void, effect: Effect) {
    return {
      effectId: effect.effectId,
      cursor: Cursor.encode(Effects.cursor(effect)),
      bytes: effect.bytes,
      hash: effect.hash,
    };
  }

  #log(field: Field, after: bigint | undefined) {
    return this.ctx.db.query("effects").withIndex("by_fieldid_and_epoch_and_appendcursor", (q) => {
      const range = q.eq("fieldId", field._id).eq("epoch", field.epoch);
      return after === undefined ? range : range.gt("appendCursor", after);
    });
  }

  /** The effect this field applied under `effectId`, or `null`. */
  read(field: Field, effectId: string): Promise<Effect | null> {
    return this.ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_effectid", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("effectId", effectId),
      )
      .unique();
  }

  /** Up to `limit` effects past `after`, oldest first. */
  tail(field: Field, after: bigint | undefined, limit: number): Promise<Effect[]> {
    return this.#log(field, after).take(limit);
  }

  /**
   * One page of a field's log past `after`, oldest first. The effects one mutation applied share a
   * cursor, and a cursor is the only place a page can end: a page that would end inside such a run
   * carries the rest of the run too, so the cursor it continues from names a boundary every replica
   * agrees on.
   */
  async page(
    field: Field,
    after: bigint | undefined,
    limit: number,
  ): Promise<{ effects: Effect[]; continueCursor: bigint | undefined }> {
    const page = await this.#log(field, after)
      .order("asc")
      .take(limit + 1);
    if (page.length <= limit) return { effects: page, continueCursor: undefined };
    const effects = page.slice(0, limit);
    const last = effects.at(-1);
    const next = page[limit];
    if (last === undefined || next === undefined) return { effects, continueCursor: undefined };
    const cursor = Effects.cursor(last);
    if (Effects.cursor(next) === cursor) {
      const rest = await this.ctx.db
        .query("effects")
        .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
          q
            .eq("fieldId", field._id)
            .eq("epoch", field.epoch)
            .eq("appendCursor", cursor)
            .gt("ordinal", last.ordinal ?? 0),
        )
        .order("asc")
        .collect();
      effects.push(...rest);
    }
    return { effects, continueCursor: cursor };
  }

  /** The cursor of the field's newest effect, or `undefined` for an empty log. */
  async latest(field: Field): Promise<bigint | undefined> {
    const latest = await this.#log(field, undefined).order("desc").first();
    return latest === null ? undefined : Effects.cursor(latest);
  }

  /**
   * The field's latest cursor and, while the field is active, its newest effects — newest-first
   * from the index, oldest-first on the wire. One more than the window is read so `after` names the
   * cursor the window follows; a window that reaches the first effect follows nothing.
   *
   * One read serves both the field's cursor and its window: the newest effect heads the page, and
   * a quiet field's page costs the same as its head alone.
   */
  async recent(field: Field): Promise<{ latestCursor?: string; recent?: RecentTail }> {
    const newest = await this.#log(field, undefined)
      .order("desc")
      .take(RECENT_TAIL_EFFECTS + 1);
    const latest = newest[0];
    if (latest === undefined) return {};
    const latestCursor = Cursor.encode(Effects.cursor(latest));
    if (readTime() - latest._creationTime > RECENT_TAIL_ACTIVE_MS) return { latestCursor };
    let window: Effect[] = [];
    let bytes = 0;
    let after: string | null = null;
    for (const [index, effect] of newest.entries()) {
      const oversized = bytes + effect.bytes.byteLength > RECENT_TAIL_BYTES;
      if (index === RECENT_TAIL_EFFECTS || (oversized && window.length > 0)) {
        // The effects one mutation applied share a cursor and travel together: a window that
        // would cut into that run starts after the whole run instead.
        const boundary = Effects.cursor(effect);
        window = window.filter((held) => Effects.cursor(held) !== boundary);
        after = Cursor.encode(boundary);
        break;
      }
      bytes += effect.bytes.byteLength;
      window.push(effect);
    }
    window.reverse();
    return { latestCursor, recent: { after, effects: window.map(Effects.wire) } };
  }

  /** Append an applied effect at this commit's cursor, `ordinal` among the commit's effects. */
  write(
    this: Effects<MutationCtx>,
    field: Field,
    effect: MergeEffect,
    ordinal: number,
  ): Promise<Id<"effects">> {
    return this.ctx.db.insert("effects", {
      effectId: effect.effectId,
      table: effect.table,
      rowId: effect.rowId,
      field: effect.field,
      kind: effect.kind,
      actorId: effect.actorId,
      intent: effect.intent,
      bytes: effect.payload,
      hash: effect.hash,
      createdAt: readTime(),
      state: "applied",
      fieldId: field._id,
      epoch: field.epoch,
      appendCursor: this.ctx.db.vars.commitTs,
      ordinal,
    });
  }

  /** Whether an applied row carries the same causal bytes and intent as a replayed effect. */
  static same(this: void, row: Effect, effect: MergeEffect): boolean {
    const left = new Uint8Array(row.bytes);
    const right = new Uint8Array(effect.payload);
    return (
      row.hash === effect.hash &&
      row.actorId === effect.actorId &&
      row.table === effect.table &&
      row.field === effect.field &&
      row.kind === effect.kind &&
      JSON.stringify(row.intent) === JSON.stringify(effect.intent) &&
      left.length === right.length &&
      left.every((byte, index) => byte === right[index])
    );
  }

  /** Delete up to `limit` effects of one epoch; `isDone` once the epoch's log is empty. */
  async remove(
    this: Effects<MutationCtx>,
    fieldId: Id<"fields">,
    epoch: number,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    const effects = await this.ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
        q.eq("fieldId", fieldId).eq("epoch", epoch),
      )
      .take(limit + 1);
    const page = effects.slice(0, limit);
    for (const effect of page) await this.ctx.db.delete("effects", effect._id);
    return { deleted: page.length, isDone: effects.length <= limit };
  }
}
