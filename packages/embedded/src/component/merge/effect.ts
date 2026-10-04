import type { Infer } from "convex/values";

import { hostedError } from "../../lib/error";
import type { mergeEffectValidator } from "../model";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { read as readTime } from "../time";
import type { Placed } from "./admission";
import { ClockTrie, Paths } from "../../merge/clock.js";
import { Update } from "../../merge/frame.js";
import { hex, unhex } from "../../merge/identity.js";
import { Refusal } from "../../merge/refusal.js";
import { Image, type Fact, type Filed } from "./image.js";
import { Nodes } from "./nodes.js";

type Field = Doc<"fields">;
type Effect = Doc<"effects">;
type MergeEffect = Infer<typeof mergeEffectValidator>;
/** A placed group below a state image's cut, as a witness naming it is resolved. */
type Known = {
  readonly fact: Fact;
  readonly context?: Filed;
  readonly bodies: readonly Uint8Array[];
};
/** The state image a field's newest checkpoint stands on, as a caller already read it; `null` for none. */
type Standing = { readonly through?: bigint } | null;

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
/** The whole tail a disclosing result carries per field: small, since a list carries many. */
export const LISTED_TAIL = { effects: 32, bytes: 16 * 1024 };

/**
 * A field's causal log — one row per applied effect, ordered by the commit that appended it — and
 * the clock over the groups those effects applied, one `groups` row per group, written once. A
 * frame's context is proven by reading exactly the rows its leaves name, so pushes appending
 * concurrently to one field touch disjoint rows; a leaf the field has not applied is early, not
 * wrong, and the frame is deferred rather than refused.
 */
export class Effects<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  /** A cursor on the wire is the commit timestamp as a fixed-width decimal, so strings order as the timestamps do. */
  static encode(this: void, cursor: bigint): string {
    return cursor.toString().padStart(20, "0");
  }

  static decode(this: void, cursor: string): bigint | undefined {
    return /^[0-9]{20}$/.test(cursor) ? BigInt(cursor) : undefined;
  }

  /** The cursor of an applied effect: a read never sees the placeholder the appending write holds. */
  static cursor(this: void, effect: Effect): bigint {
    if (typeof effect.appendCursor !== "bigint") {
      throw hostedError("EMBEDDED_INVARIANT", "merge causal log contains an uncommitted effect.");
    }
    return effect.appendCursor;
  }

  static wire(this: void, effect: Effect) {
    return {
      effectId: effect.effectId,
      cursor: Effects.encode(Effects.cursor(effect)),
      bytes: effect.bytes,
      hash: effect.hash,
    };
  }

  /** The field's log past `after`, oldest first. */
  log(field: Field, after: bigint | undefined) {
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

  /**
   * Whether `actorId` already writes a field other than `field`. An actor writes exactly one
   * field, so the first effect it lands binds it; the seed actor is every field's and binds none.
   */
  async foreign(field: Field, actorId: string): Promise<boolean> {
    const bound = await this.ctx.db
      .query("effects")
      .withIndex("by_actorid", (q) => q.eq("actorId", actorId))
      .first();
    return bound !== null && bound.fieldId !== field._id;
  }

  /** Up to `limit` effects past `after`, oldest first. */
  tail(field: Field, after: bigint | undefined, limit: number): Promise<Effect[]> {
    return this.log(field, after).take(limit);
  }

  /**
   * One page of a field's log past `after`, oldest first. The effects one mutation applied share a
   * cursor, and a cursor is the only place a page can end: a page that would end inside such a run
   * carries the rest of the run too, so the cursor it continues from names a boundary every replica
   * agrees on.
   */
  async page(field: Field, after: bigint | undefined, limit: number, image?: Standing) {
    const page = await this.log(field, after).take(limit + 1);
    const effects = page.slice(0, limit);
    const last = effects.at(-1);
    const next = page[limit];
    if (last === undefined || next === undefined) {
      return {
        effects: await this.#wired(field, effects, image),
        continueCursor: null,
        isDone: true,
      };
    }
    const cursor = Effects.cursor(last);
    if (Effects.cursor(next) === cursor) {
      const rest = await this.ctx.db
        .query("effects")
        .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
          q
            .eq("fieldId", field._id)
            .eq("epoch", field.epoch)
            .eq("appendCursor", cursor)
            .gt("ordinal", last.ordinal),
        )
        .collect();
      effects.push(...rest);
    }
    return {
      effects: await this.#wired(field, effects, image),
      continueCursor: Effects.encode(cursor),
      isDone: false,
    };
  }

  /**
   * The field's latest cursor and, while the field is active, its newest effects — newest-first
   * from the index, oldest-first on the wire. One more than the window is read so `after` names the
   * cursor the window follows; a window that reaches the first effect follows nothing.
   */
  async recent(field: Field, image?: Standing) {
    const newest = await this.log(field, undefined)
      .order("desc")
      .take(RECENT_TAIL_EFFECTS + 1);
    const latest = newest[0];
    if (latest === undefined) return {};
    const latestCursor = Effects.encode(Effects.cursor(latest));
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
        after = Effects.encode(boundary);
        break;
      }
      bytes += effect.bytes.byteLength;
      window.push(effect);
    }
    // A window the newest commit's own run overflows carries nothing; the replica fetches it.
    if (window.length === 0) return { latestCursor };
    window.reverse();
    return { latestCursor, recent: { after, effects: await this.#wired(field, window, image) } };
  }

  /**
   * The tail since `through`, the checkpoint cursor the manifest names, oldest first, when it fits
   * `bound`: a device that has never held the field admits the result as it stands, and one that
   * holds the checkpoint needs nothing more. A tail past the bound falls back to the recent window
   * and the device fetches the rest causally.
   */
  async whole(
    field: Field,
    through: bigint | undefined,
    bound: { effects: number; bytes: number },
    image?: Standing,
  ) {
    const effects = await this.log(field, through).take(bound.effects + 1);
    let bytes = 0;
    for (const effect of effects) bytes += effect.bytes.byteLength;
    if (effects.length > bound.effects || bytes > bound.bytes)
      return await this.recent(field, image);
    const latest = effects.at(-1);
    if (latest === undefined) {
      const newest = await this.log(field, undefined).order("desc").first();
      return newest === null ? {} : { latestCursor: Effects.encode(Effects.cursor(newest)) };
    }
    return {
      latestCursor: Effects.encode(Effects.cursor(latest)),
      recent: {
        after: through === undefined ? null : Effects.encode(through),
        effects: await this.#wired(field, effects, image),
      },
    };
  }

  /**
   * Effects as the wire carries them. For a field standing on a state image, each carries what its
   * frames' witnesses name at or below the image's cut, which a replica that installed the image
   * did not receive: those groups' facts and the contexts they stood on, each trie whole. Each
   * effect carries its own, since a replica may take any suffix of a page.
   */
  async #wired(field: Field, effects: readonly Effect[], standing?: Standing) {
    const image = standing === undefined ? await this.#image(field) : standing;
    if (image === null) return effects.map(Effects.wire);
    const known = new Map<string, Known | null>();
    // A group an earlier effect of the answer carries lies past the cut: the replica places it.
    const carried = new Set<string>();
    const nodes = new Nodes(this.ctx, field, new Paths());
    const wired = [];
    for (const effect of effects) {
      const named = new Set<string>();
      try {
        for (const frame of Update.decode(new Uint8Array(effect.bytes)).frames) {
          for (const id of frame.witness.named) if (!carried.has(id)) named.add(id);
          carried.add(frame.group.id);
        }
      } catch (error) {
        if (!(error instanceof Refusal)) throw error;
      }
      const shipped: Known[] = [];
      for (const id of named) {
        if (!known.has(id)) known.set(id, await this.#known(field, id, image.through, nodes));
        const held = known.get(id);
        if (held) shipped.push(held);
      }
      if (shipped.length === 0) {
        wired.push(Effects.wire(effect));
        continue;
      }
      const contexts = new Map<string, Filed>();
      const bodies = new Map<string, Uint8Array>();
      for (const { context, bodies: each } of shipped) {
        if (context !== undefined) contexts.set(hex(context[0]), context);
        for (const body of each) bodies.set(hex(body), body);
      }
      const learned = Image.learned({
        facts: shipped.map(({ fact }) => fact),
        contexts: [...contexts.values()],
        nodes: [...bodies.values()],
      });
      wired.push({ ...Effects.wire(effect), learned: learned.slice().buffer });
    }
    return wired;
  }

  /** Whether a group placed at `cursor` lies at or below an image's cut `through`; a restore's precede every effect. */
  static #below(cursor: unknown, through: bigint | undefined): boolean {
    return typeof cursor !== "bigint" || (through !== undefined && cursor <= through);
  }

  /** The state image the field's newest checkpoint stands on, or `null` when it has none. */
  async #image(field: Field): Promise<Standing> {
    const [newest] = await this.ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch),
      )
      .order("desc")
      .take(1);
    return newest?.image ?? null;
  }

  /**
   * The placed group `id` when a replica standing on the field's state image may not know it: it
   * lies at or below the image's cut `through` (a restore's groups precede every effect) and its
   * actor placed another there after it. Its fact and, when it stood on one, its context with
   * that trie's every branch; `null` for any other group, or one with no context root to name.
   */
  async #known(
    field: Field,
    id: string,
    through: bigint | undefined,
    nodes: Nodes,
  ): Promise<Known | null> {
    const group = await this.ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("groupId", id),
      )
      .unique();
    const [actor = "", counter = ""] = id.split(":");
    const root = group?.root;
    if (group === null || !Effects.#below(group.appendCursor, through) || root === undefined)
      return null;
    // Its actor's latest group at the cut is in the image's clock, and in that of every older
    // image a replica could stand on, or that replica placed it from the frames past its cut.
    const next = await this.ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
        q
          .eq("fieldId", field._id)
          .eq("epoch", field.epoch)
          .eq("groupId", `${actor}:${BigInt(counter) + 1n}`),
      )
      .unique();
    if (next === null || !Effects.#below(next.appendCursor, through)) return null;
    const row = await this.ctx.db
      .query("contexts")
      .withIndex("by_fieldid_and_epoch_and_root", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("root", root),
      )
      .unique();
    if (row === null)
      throw hostedError("EMBEDDED_INVARIANT", "A placed group's context is not stored.");
    const summary = new Uint8Array(row.trie);
    const trie = ClockTrie.stored(summary, nodes.paths);
    await nodes.whole(trie);
    return {
      fact: {
        actor: unhex(actor),
        counter: BigInt(counter),
        height: group.height,
        cut: unhex(root),
      },
      context: [unhex(root), summary],
      bodies: [...trie.bodies()].map(([, body]) => body),
    };
  }

  /** Whether an applied row is the replayed effect: same digest over the bytes, author, row, and intent. */
  static same(this: void, row: Effect, effect: MergeEffect): boolean {
    return (
      row.hash === effect.hash &&
      row.actorId === effect.actorId &&
      row.rowId === effect.rowId &&
      JSON.stringify(row.intent) === JSON.stringify(effect.intent)
    );
  }

  /**
   * Append an applied effect at this commit's cursor, `ordinal` among the commit's effects, and
   * record the groups it applied at the heights they were placed at.
   */
  async write(
    this: Effects<MutationCtx>,
    field: Field,
    effect: MergeEffect,
    ordinal: number,
    groups: readonly Placed[],
  ): Promise<Id<"effects">> {
    const id = await this.ctx.db.insert("effects", {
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
      fieldId: field._id,
      epoch: field.epoch,
      appendCursor: this.ctx.db.vars.commitTs,
      ordinal,
    });
    await this.append(field, effect.effectId, groups, this.ctx.db.vars.commitTs);
    return id;
  }

  /**
   * Record placed groups on the field's clock. Groups without a cursor are a restore's, placed in
   * the epoch it opens, which holds no context yet.
   */
  async append(
    this: Effects<MutationCtx>,
    field: Field,
    effectId: string,
    groups: readonly Placed[],
    appendCursor?: MutationCtx["db"]["vars"]["commitTs"],
  ): Promise<void> {
    const written = new Set<string>();
    for (const { groupId, height, known, root, context } of groups) {
      await this.ctx.db.insert("groups", {
        fieldId: field._id,
        epoch: field.epoch,
        groupId,
        effectId,
        height,
        operations: [...known.operations],
        digest: known.digest,
        root,
        ...(appendCursor === undefined ? {} : { appendCursor }),
      });
      if (written.has(root)) continue;
      written.add(root);
      const held =
        appendCursor === undefined
          ? null
          : await this.ctx.db
              .query("contexts")
              .withIndex("by_fieldid_and_epoch_and_root", (q) =>
                q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("root", root),
              )
              .first();
      if (held === null) {
        // The trie's branches first, so a row naming the context always reads back whole.
        const trie = context.trie();
        await new Nodes(this.ctx, field, new Paths()).write(trie);
        await this.ctx.db.insert("contexts", {
          fieldId: field._id,
          epoch: field.epoch,
          root,
          trie: trie.summary.slice().buffer,
        });
      }
    }
  }

  /**
   * The actors of up to `limit` effects past `after`, read from their groups rather than their
   * payloads; `undefined` when more effects than that follow. A group's actor is its id's prefix.
   * A restored group carries no cursor and sorts below every effect's, so it never follows one.
   */
  async actors(
    field: Field,
    after: bigint | undefined,
    limit: number,
  ): Promise<ReadonlySet<string> | undefined> {
    const effects = new Set<string>();
    const actors = new Set<string>();
    const groups = this.ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) => {
        const range = q.eq("fieldId", field._id).eq("epoch", field.epoch);
        return after === undefined
          ? range.gte("appendCursor", 0n)
          : range.gt("appendCursor", after);
      });
    for await (const group of groups) {
      effects.add(group.effectId);
      if (effects.size > limit) return undefined;
      actors.add(group.groupId.slice(0, group.groupId.indexOf(":")));
    }
    return actors;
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
