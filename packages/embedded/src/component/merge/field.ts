import { Reference } from "../../lib/reference";
import { Clock, ClockTrie, type Context, Paths } from "../../merge/clock";
import { type Frame, Update } from "../../merge/frame";
import { hex, identityKeyOf, lineageKey, provisionalKey, unhex } from "../../merge/identity";
import { Refusal } from "../../merge/refusal";
import { bytesHash } from "../../lib/hash";
import { Blobs } from "../blob";
import type { internal } from "../_generated/api";
import { Arena, type ArenaFold } from "./arena";
import { Image, type Fact, type Filed } from "./image";
import { Nodes } from "./nodes";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import {
  IMAGE_FLOOR_BYTES,
  MAX_MERGE_FIELDS_PER_ROW,
  MAX_SOURCE_BYTES,
  MAX_SOURCE_EFFECTS,
} from "../bounds";
import { read as readTime } from "../time";
import { Retention } from "../retention";
import { Effects } from "./effect";
import type { MergeKind } from "./engine";
import { hostedError } from "../../lib/error";

const MIN_FOLD_TAIL_EFFECTS = 4;
const IMAGE = Reference.make<typeof internal.protocol.image>("protocol:image");
/**
 * What one fold execution folds: operations plus frames, in whole commits, at least one. Every
 * cost a fold pays grows with its slice, so this bounds each execution whatever the tail holds.
 */
export const FOLD_OPERATIONS = 512;
/**
 * A group placed at a multiple of this height, or whose work reaches this share of a fold's
 * budget, asks the deployment to fold the field: one writer's unfolded tail stays under the
 * budget without a push reading what another push or the fold writes.
 */
export const FOLD_EVERY_HEIGHT = 32n;
export const FOLD_GROUP_OPERATIONS = FOLD_OPERATIONS / Number(FOLD_EVERY_HEIGHT);
/** The tail bytes one fold execution reads, beside its operations. */
const FOLD_BYTES = 2 * 1024 * 1024;
/**
 * The unfolded tail a push leaves: one that would pass either folds a slice in the push's own
 * transaction first. Half of what a read of the tail affords: it reads the tail's effects, groups
 * and contexts as ranges, about six documents an effect under Convex's 32,000 (so about 5.1k
 * effects), and at most `MAX_SOURCE_BYTES` of it. A slice of at least one commit keeps every read
 * answering however far the scheduled folds fall behind.
 */
export const BACKLOG_EFFECTS = 2_560;
export const BACKLOG_BYTES = MAX_SOURCE_BYTES / 2;

type Field = Doc<"fields">;
type Checkpoint = Doc<"checkpoints">;
type Address = { table: string; rowId: string; field: string };
type Settlement = {
  mutationId: string;
  inserts: readonly { ordinal: number; table: string; id: string }[];
};

/** A field's newest checkpoint and the frames its tail placed since, with their heights. */
export interface Tail {
  readonly checkpoint: Checkpoint | undefined;
  readonly frames: readonly Frame[];
  readonly heights: ReadonlyMap<string, bigint>;
  /** The context of a frame the tail carries but the field has not placed: a preview's. */
  readonly contexts?: ReadonlyMap<string, Context>;
  /** The stored context tries the tail's pushes filed, by root: what its groups mostly stand on. */
  readonly roots?: ReadonlyMap<string, ArrayBuffer>;
  /** The tail's effects and their bytes, as a read's budget counts them. */
  readonly effects: number;
  readonly bytes: number;
}

/**
 * The collaborative fields of the application's rows, one row per field, with the folded
 * checkpoint it stands on and the lineage that names it.
 */
/** A replica-minted id: its table and random prefix, then a sixteen-digit hex counter. */
const MINTED = /^([^|]+\|[0-9a-f]{16})([0-9a-f]{16})$/;
/** Consecutive counters one `mints` page holds. */
const MINT_PAGE = 32;

export class Fields<Ctx extends QueryCtx = QueryCtx> {
  constructor(private readonly ctx: Ctx) {}

  read(at: Address): Promise<Field | null> {
    return this.ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) =>
        q.eq("table", at.table).eq("rowId", at.rowId).eq("field", at.field),
      )
      .unique();
  }

  /** A row's fields, or `undefined` when there are more than a row may hold. */
  async list(table: string, rowId: string): Promise<Field[] | undefined> {
    const fields = await this.ctx.db
      .query("fields")
      .withIndex("by_table_and_rowid_and_field", (q) => q.eq("table", table).eq("rowId", rowId))
      .take(MAX_MERGE_FIELDS_PER_ROW + 1);
    return fields.length > MAX_MERGE_FIELDS_PER_ROW ? undefined : fields;
  }

  /** Whether the field holds any causal state: a checkpoint, or one placed group. */
  async occupied(field: Field): Promise<boolean> {
    const [checkpoint, group] = await Promise.all([
      this.checkpoint(field),
      this.ctx.db
        .query("groups")
        .withIndex("by_fieldid_and_groupid", (q) => q.eq("fieldId", field._id))
        .first(),
    ]);
    return checkpoint !== undefined || group !== null;
  }

  /** The field's furthest checkpoint, or `undefined` before its first fold. */
  async checkpoint(field: Field): Promise<Checkpoint | undefined> {
    const [checkpoint] = await this.ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", field._id))
      .order("desc")
      .take(1);
    return checkpoint;
  }

  /**
   * A checkpoint as the wire carries it: its state image, named by the image's blob, which never
   * changes, so a replica paging it reads one image or is told it is stale. A checkpoint before
   * its first image carries none, and a replica reads the field's log instead.
   */
  static manifest(this: void, checkpoint: Checkpoint | undefined) {
    const image = checkpoint?.image;
    if (image === undefined || checkpoint?.imageBlobId === undefined) return undefined;
    return {
      id: checkpoint.imageBlobId,
      bytes: image.bytes,
      hash: image.hash,
      ...(image.through === undefined ? {} : { throughCursor: Effects.encode(image.through) }),
    };
  }

  /**
   * The field's newest checkpoint and the frames its tail placed since, in delivery order, each
   * with the height it was placed at: what a fold would append, read without the checkpoint's
   * bytes.
   */
  async tail(field: Field): Promise<Tail> {
    const checkpoint = await this.checkpoint(field);
    const after = checkpoint?.throughCursor;
    const tail = await new Effects(this.ctx).tail(field, after, MAX_SOURCE_EFFECTS + 1);
    if (tail.length > MAX_SOURCE_EFFECTS) {
      throw hostedError("EMBEDDED_INVARIANT", "merge field tail exceeds its bounded source.");
    }
    const bytes = tail.reduce((total, effect) => total + effect.bytes.byteLength, 0);
    if (bytes > MAX_SOURCE_BYTES)
      throw hostedError("EMBEDDED_INVARIANT", "merge field bytes exceed its bounded source.");
    const through = tail.at(-1)?.appendCursor;
    const { frames, heights } = await this.#appended(
      field,
      after,
      typeof through === "bigint" ? through : undefined,
      tail.map((effect) => ({
        effectId: effect.effectId,
        frames: Update.decode(new Uint8Array(effect.bytes)).frames,
      })),
    );
    const roots = new Map<string, ArrayBuffer>();
    if (typeof through === "bigint")
      for await (const stored of this.ctx.db
        .query("contexts")
        .withIndex("by_fieldid_and_appendcursor", (q) => {
          const range = q.eq("fieldId", field._id);
          return (
            after === undefined ? range.gte("appendCursor", 0n) : range.gt("appendCursor", after)
          ).lte("appendCursor", through);
        }))
        roots.set(stored.root, stored.trie);
    return {
      checkpoint,
      frames,
      heights,
      roots,
      bytes,
      effects: tail.length,
    };
  }

  /** Each frame's group at the height its row records it placed at. */
  static #placed(
    frames: readonly Frame[],
    heights: ReadonlyMap<string, bigint>,
  ): { readonly group: Frame["group"]; readonly height: bigint }[] {
    return frames.map(({ group }) => {
      const height = heights.get(group.id);
      if (height === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "merge tail names a group with no placement.");
      return { group, height };
    });
  }

  /**
   * The field's clock without its history: the one its checkpoint stores, carried over the groups
   * its tail placed. `undefined` when the stored clock withholds a group, which only replaying the
   * checkpoint's frames releases.
   */
  async clock(field: Field, tail?: Tail): Promise<Clock> {
    const { checkpoint, frames, heights } = tail ?? (await this.tail(field));
    const lineage = unhex(await this.canonical(field));
    const nodes = new Nodes(this.ctx, field, new Paths());
    const trie = await Fields.#trie(checkpoint, Fields.#placed(frames, heights), nodes);
    return Clock.paged(trie, nodes.paths, lineage);
  }

  /**
   * The field's clock trie: the one its checkpoint files, with each of `groups` placed as its
   * actor's leaf where it is that actor's latest. A placement opens its actor's path alone, so it
   * costs a log factor of the field's writers, never their number.
   */
  static async #trie(
    checkpoint: Checkpoint | undefined,
    groups: readonly { readonly group: Frame["group"]; readonly height: bigint }[],
    nodes: Nodes,
  ): Promise<ClockTrie> {
    // The arena's causal page names the clock's summary, so a summary altered beside it is found.
    if (
      checkpoint !== undefined &&
      Arena.causal(checkpoint.clock).digest !== checkpoint.arena.causal
    )
      throw hostedError("EMBEDDED_INVARIANT", "A field's stored clock is malformed.");
    let trie = ClockTrie.stored(
      new Uint8Array(checkpoint?.clock ?? new ArrayBuffer(0)),
      nodes.paths,
    );
    for (const { group, height } of groups) {
      const actor = unhex(group.actorId);
      if (actor.length !== 16 || !/^(0|[1-9][0-9]*)$/.test(group.counter))
        throw hostedError("EMBEDDED_INVARIANT", "A field's clock holds an actor that is not one.");
      const counter = BigInt(group.counter);
      const stood = trie;
      trie = await nodes.run(() => {
        const held = stood.get(actor);
        return held === undefined || counter >= held.counter
          ? stood.with({ actor, counter, height }, nodes.paths)
          : stood;
      });
    }
    return trie;
  }

  /**
   * A slice of a field's tail folded onto its checkpoint, off the push path. A push only appends
   * and schedules a fold; the fold reads the checkpoint row and at most {@link FOLD_OPERATIONS} of
   * the tail at one snapshot, and writes through a mutation that reads nothing a push writes, so
   * neither conflicts with the other. A fold another fold overtook writes nothing; `more` says the
   * tail runs past the slice.
   *
   * A checkpoint holds no history: it is the arena the slice advances, the stored clock carried
   * over the frames the slice placed, and how many bytes of log it has folded. `null` when nothing
   * is due to fold.
   */
  async foldRead(fieldId: Id<"fields">) {
    const field = await this.ctx.db.get("fields", fieldId);
    if (!field || field.detached) return null;
    const checkpoint = await this.checkpoint(field);
    const after = checkpoint?.throughCursor;
    const effects = new Effects(this.ctx);
    // A tail too short to fold is skipped, unless what it names is work enough that a read
    // applying it would spend what folding it does.
    const head = await effects.tail(field, after, MIN_FOLD_TAIL_EFFECTS);
    if (
      head.length < MIN_FOLD_TAIL_EFFECTS &&
      head.reduce((total, effect) => total + Fields.#work(effect.bytes), 0) < FOLD_GROUP_OPERATIONS
    ) {
      return null;
    }
    const tail: { effectId: string; frames: readonly Frame[] }[] = [];
    let through: bigint | undefined;
    let spent = 0;
    let read = 0;
    let more = false;
    for await (const effect of effects.log(field, after)) {
      const cursor = effect.appendCursor;
      if (typeof cursor !== "bigint") break;
      // A slice ends only between commits: the checkpoint's cursor names every effect at it.
      if ((spent >= FOLD_OPERATIONS || read >= FOLD_BYTES) && cursor !== through) {
        more = true;
        break;
      }
      if (tail.length >= MAX_SOURCE_EFFECTS) {
        throw hostedError("EMBEDDED_INVARIANT", "merge field tail exceeds its bounded source.");
      }
      const { frames } = Update.decode(new Uint8Array(effect.bytes));
      tail.push({ effectId: effect.effectId, frames });
      for (const frame of frames) spent += Arena.weight(frame);
      read += effect.bytes.byteLength;
      through = cursor;
    }
    if (through === undefined) return null;
    const { frames, heights } = await this.#appended(field, after, through, tail);
    const nodes = new Nodes(this.ctx, field, new Paths());
    const trie = await Fields.#trie(checkpoint, Fields.#placed(frames, heights), nodes);
    const clock = trie.summary.slice().buffer;
    const arena = await new Arena(this.ctx).fold(field, checkpoint, frames, heights, clock);
    return {
      arena,
      bytes: (checkpoint?.bytes ?? 0) + read,
      effects: (checkpoint?.effects ?? 0) + tail.length,
      clock,
      nodes: await nodes.fresh(trie),
      through,
      supersedes: checkpoint?._id ?? null,
      more,
    };
  }

  /** The order work an effect's frames carry; none for bytes that do not decode, as before. */
  static #work(bytes: ArrayBuffer): number {
    let frames: readonly Frame[];
    try {
      frames = Update.decode(new Uint8Array(bytes)).frames;
    } catch (error) {
      if (error instanceof Refusal) return 0;
      throw error;
    }
    return frames.reduce((total, frame) => total + Arena.work(frame), 0);
  }

  /**
   * The tail's frames a checkpoint gains, in delivery order. A frame joins in the effect whose push
   * placed it; one the field already held when it arrived again places nothing, and the log keeps
   * no row naming it for that effect.
   */
  async #appended(
    field: Field,
    after: bigint | undefined,
    through: bigint | undefined,
    tail: readonly { effectId: string; frames: readonly Frame[] }[],
  ) {
    const placed = new Map<string, string>();
    const heights = new Map<string, bigint>();
    for await (const group of this.ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_appendcursor", (q) => {
        const range = q.eq("fieldId", field._id);
        const from =
          after === undefined ? range.gte("appendCursor", 0n) : range.gt("appendCursor", after);
        return through === undefined ? from : from.lte("appendCursor", through);
      })) {
      placed.set(group.groupId, group.effectId);
      heights.set(group.groupId, group.height);
    }
    const joined = new Set<string>();
    const again: string[] = [];
    const frames = tail.flatMap((effect) =>
      effect.frames.filter((frame) => {
        const id = frame.group.id;
        if (placed.get(id) !== effect.effectId) {
          if (!joined.has(id)) again.push(id);
          return false;
        }
        placed.delete(id);
        joined.add(id);
        return true;
      }),
    );
    // The log and its index agree, or the fold refuses: every row past the checkpoint is joined by
    // its own effect's frame, and a frame arriving again was held before the checkpoint.
    if (placed.size > 0)
      throw hostedError(
        "EMBEDDED_INVARIANT",
        "merge field index names a group its log does not carry.",
      );
    for (const id of again) {
      const row = await this.ctx.db
        .query("groups")
        .withIndex("by_fieldid_and_groupid", (q) => q.eq("fieldId", field._id).eq("groupId", id))
        .unique();
      const cursor = row?.appendCursor;
      if (!row || (typeof cursor === "bigint" && (after === undefined || cursor > after))) {
        throw hostedError(
          "EMBEDDED_INVARIANT",
          "merge field log carries a group its index does not place.",
        );
      }
    }
    return { frames, heights };
  }

  /**
   * Write the folded checkpoint over the one it read, unless another fold moved the field first:
   * whether it wrote.
   */
  async foldWrite(
    this: Fields<MutationCtx>,
    args: {
      fieldId: Id<"fields">;
      throughCursor: bigint;
      supersedes: Id<"checkpoints"> | null;
      bytes: number;
      effects: number;
      clock: ArrayBuffer;
      nodes: readonly { key: string; body: ArrayBuffer }[];
      arena: ArenaFold;
    },
  ): Promise<boolean> {
    const field = await this.ctx.db.get("fields", args.fieldId);
    if (!field || field.detached) return false;
    const current = await this.checkpoint(field);
    if ((current?._id ?? null) !== args.supersedes) return false;
    await new Nodes(this.ctx, field, new Paths()).file(args.nodes);
    const retention = new Retention(this.ctx);
    // A superseded checkpoint someone still reads stays, with the image it names.
    const kept = current !== undefined && (await retention.protects(current));
    const arena = await new Arena(this.ctx).write(field, args.arena);
    await this.ctx.db.insert("roots", {
      fieldId: field._id,
      cursor: this.ctx.db.vars.commitTs,
      through: args.throughCursor,
      root: arena,
    });
    const { bytes } = args;
    // A newer checkpoint stands on the same state image until the next one is written.
    const image =
      current?.imageBlobId === undefined || current.image === undefined
        ? {}
        : { imageBlobId: current.imageBlobId, image: current.image };
    await this.checkpointWrite(field, {
      throughCursor: args.throughCursor,
      bytes,
      effects: args.effects,
      clock: args.clock,
      arena,
      ...image,
    });
    const tail = await this.ctx.db
      .query("tails")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .unique();
    if (tail !== null)
      await this.ctx.db.patch("tails", tail._id, {
        foldedEffects: args.effects,
        foldedBytes: bytes,
      });
    if (Fields.#due({ bytes, ...image })) {
      await this.ctx.scheduler.runAfter(0, IMAGE, { fieldId: field._id });
    }
    // It stays for collection to take once released.
    if (current && !kept) await this.checkpointRemove(current, 2);
    if (kept) await retention.schedule(field._id);
    return true;
  }

  /**
   * Whether a checkpoint of `bytes` of history is due a new state image: it has none, or it has
   * folded at least that image's size and {@link IMAGE_FLOOR_BYTES} since, so writing images costs
   * the history once over and a pull reads at most that much history past one.
   */
  static #due(checkpoint: { bytes: number; image?: Checkpoint["image"] }): boolean {
    const image = checkpoint.image;
    return (
      image === undefined ||
      checkpoint.bytes - image.logBytes >= Math.max(IMAGE_FLOOR_BYTES, image.bytes)
    );
  }

  /**
   * Write the state image of the field at its current checkpoint when one is due, read off the
   * checkpoint's arena values and the clock it stores: each actor's latest group with its height
   * and the context it stood on, and those contexts' tries whole.
   */
  async image(this: Fields<MutationCtx>, fieldId: Id<"fields">): Promise<void> {
    const field = await this.ctx.db.get("fields", fieldId);
    if (!field || field.detached) return;
    const checkpoint = await this.checkpoint(field);
    if (checkpoint === undefined || !Fields.#due(checkpoint)) return;
    const { arena } = checkpoint;
    const lineage = unhex(await this.canonical(field));
    const nodes = new Nodes(this.ctx, field, new Paths());
    const trie = ClockTrie.stored(new Uint8Array(checkpoint.clock), nodes.paths);
    await nodes.whole(trie);
    const leaves = [...trie.leaves()];
    const facts: Fact[] = [];
    const contexts: Filed[] = [];
    const bodies = new Map<string, Uint8Array>();
    for (const leaf of leaves) {
      const group = await this.ctx.db
        .query("groups")
        .withIndex("by_fieldid_and_groupid", (q) =>
          q.eq("fieldId", field._id).eq("groupId", `${hex(leaf.actor)}:${leaf.counter}`),
        )
        .unique();
      const root = group?.root;
      if (root === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "A placed group's row names no context root.");
      facts.push({
        actor: leaf.actor,
        counter: leaf.counter,
        height: leaf.height,
        cut: unhex(root),
      });
      if (contexts.some(([held]) => hex(held) === root)) continue;
      const row = await this.ctx.db
        .query("contexts")
        .withIndex("by_fieldid_and_root", (q) => q.eq("fieldId", field._id).eq("root", root))
        .unique();
      if (row === null)
        throw hostedError("EMBEDDED_INVARIANT", "A placed group's context is not stored.");
      const summary = new Uint8Array(row.trie);
      const trie = ClockTrie.stored(summary, nodes.paths);
      await nodes.whole(trie);
      contexts.push([unhex(root), summary]);
      for (const [key, body] of trie.bodies()) bodies.set(key, body);
    }
    const bytes = await Image.encode({
      lineage,
      root: arena.values,
      read: new Arena(this.ctx).read(field._id, "values"),
      facts,
      contexts,
      nodes: [...bodies.values()],
    });
    const buffer = bytes.slice().buffer;
    const hash = await bytesHash(buffer);
    const blobs = new Blobs(this.ctx);
    const blobId = await blobs.write(await Blobs.split(buffer), hash);
    if (blobId === null) return;
    await this.ctx.db.patch("checkpoints", checkpoint._id, {
      imageBlobId: blobId,
      image: {
        bytes: bytes.length,
        hash,
        ...(checkpoint.throughCursor === undefined ? {} : { through: checkpoint.throughCursor }),
        logBytes: checkpoint.bytes,
      },
    });
    const previous = checkpoint.imageBlobId;
    if (previous !== undefined && previous !== blobId) {
      const released = await this.ctx.db.get("blobs", previous);
      await blobs.remove(previous, checkpoint._id, (released?.chunks ?? 0) + 2);
    }
    // The log below the new image's cut is collectable now.
    await new Retention(this.ctx).schedule(field._id);
  }

  async create(
    this: Fields<MutationCtx>,
    at: Address,
    kind: MergeKind,
    { slots = false }: { readonly slots?: boolean } = {},
  ): Promise<Field> {
    const id = await this.ctx.db.insert("fields", {
      table: at.table,
      rowId: at.rowId,
      field: at.field,
      kind,
      detached: false,
      ...(slots ? { slotted: true } : {}),
      createdAt: readTime(),
      updatedAt: readTime(),
    });
    const field = await this.ctx.db.get("fields", id);
    if (!field) throw hostedError("EMBEDDED_INVARIANT", "Created merge field was not readable.");
    return field;
  }

  /** Detach every field of each deleted row; the history stays for the revisions that reference it. */
  async detach(
    this: Fields<MutationCtx>,
    rows: readonly { table: string; rowId: string }[],
  ): Promise<void> {
    for (const row of rows) {
      const fields = await this.list(row.table, row.rowId);
      if (fields === undefined) {
        throw hostedError(
          "EMBEDDED_INVARIANT",
          `Embedded delete accepts at most ${MAX_MERGE_FIELDS_PER_ROW} merge fields per row.`,
        );
      }
      for (const field of fields) {
        if (!field.detached) {
          await this.ctx.db.patch("fields", field._id, { detached: true, updatedAt: readTime() });
        }
      }
    }
  }

  /** The field's unfolded tail, effects and bytes: what its pushes appended less what it folded. */
  async backlog(field: Field): Promise<{ effects: number; bytes: number }> {
    const tail = await this.ctx.db
      .query("tails")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .unique();
    return {
      effects: (tail?.effects ?? 0) - (tail?.foldedEffects ?? 0),
      bytes: (tail?.bytes ?? 0) - (tail?.foldedBytes ?? 0),
    };
  }

  /** Count one appended effect of `bytes` toward the field's tail. */
  async appended(this: Fields<MutationCtx>, field: Field, bytes: number): Promise<void> {
    const held = await this.ctx.db
      .query("tails")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .unique();
    if (held === null) {
      await this.ctx.db.insert("tails", {
        fieldId: field._id,
        effects: 1,
        bytes,
        foldedEffects: 0,
        foldedBytes: 0,
      });
      return;
    }
    await this.ctx.db.patch("tails", held._id, {
      effects: held.effects + 1,
      bytes: held.bytes + bytes,
    });
  }

  /**
   * Fold one slice of the field's tail in the caller's transaction, as a scheduled fold would:
   * the same read, and the same write over the checkpoint it read, so a scheduled fold racing it
   * finds that checkpoint superseded and writes nothing.
   */
  async slice(this: Fields<MutationCtx>, fieldId: Id<"fields">): Promise<void> {
    const folded = await this.foldRead(fieldId);
    if (folded === null) return;
    await this.foldWrite({
      fieldId,
      throughCursor: folded.through,
      supersedes: folded.supersedes,
      bytes: folded.bytes,
      effects: folded.effects,
      clock: folded.clock,
      nodes: folded.nodes,
      arena: folded.arena,
    });
  }

  checkpointWrite(
    this: Fields<MutationCtx>,
    field: Field,
    checkpoint: {
      throughCursor?: bigint;
      bytes: number;
      effects?: number;
      clock: ArrayBuffer;
      arena: Checkpoint["arena"];
      imageBlobId?: Id<"blobs">;
      image?: Checkpoint["image"];
    },
  ): Promise<Id<"checkpoints">> {
    const now = readTime();
    return this.ctx.db.insert("checkpoints", {
      fieldId: field._id,
      ...checkpoint,
      createdAt: now,
      updatedAt: now,
    });
  }

  /** Delete a checkpoint and, when nothing else holds its image, the image's chunks up to `limit` rows. */
  async checkpointRemove(
    this: Fields<MutationCtx>,
    checkpoint: Checkpoint,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    let deleted = 0;
    if (checkpoint.imageBlobId !== undefined) {
      const image = await new Blobs(this.ctx).remove(checkpoint.imageBlobId, checkpoint._id, limit);
      deleted += image.deleted;
      if (!image.isDone || deleted >= limit) return { deleted, isDone: false };
    }
    await this.ctx.db.delete("checkpoints", checkpoint._id);
    return { deleted: deleted + 1, isDone: true };
  }

  /** The field's lineage row, keyed by its final identity; `null` for a field never seen. */
  async #lineage(at: Address) {
    const { table, rowId, field } = at;
    const finalKey = await lineageKey({ kind: "final", table, rowId, field });
    const prior = await this.ctx.db
      .query("lineages")
      .withIndex("by_finalkey", (q) => q.eq("finalKey", finalKey))
      .unique();
    return { finalKey, prior };
  }

  /**
   * The field's canonical lineage key. A field of a row a replica inserted is canonical under the
   * provisional key its insertion derives, whenever the field is first written, because that is
   * the key its creator authored under while offline. Any other field is canonical under its
   * final key.
   */
  async canonical(at: Address): Promise<string> {
    const { finalKey, prior } = await this.#lineage(at);
    return prior?.key ?? (await this.#provisional(at)) ?? finalKey;
  }

  /** The final key the field's address derives, which a replica can derive itself. */
  final(at: Address): Promise<string> {
    return lineageKey({ kind: "final", ...at });
  }

  /** Record who inserted a row, once, so each of its fields derives its provisional key. */
  async insert(
    this: Fields<MutationCtx>,
    row: { table: string; id: string; ordinal: number },
    mutationId: string,
    lineage?: string,
  ): Promise<void> {
    const existing = await this.ctx.db
      .query("insertions")
      .withIndex("by_table_and_rowid", (q) => q.eq("table", row.table).eq("rowId", row.id))
      .unique();
    if (existing !== null) return;
    const identity = await identityKeyOf(await this.ctx.auth.getUserIdentity());
    await this.ctx.db.insert("insertions", {
      table: row.table,
      rowId: row.id,
      identityKey: identity.slice(3),
      mutationId,
      ordinal: row.ordinal,
      ...(lineage === undefined ? {} : { lineage }),
    });
    const minted = lineage === undefined ? null : MINTED.exec(lineage);
    if (minted === null) return;
    const [, prefix, digits] = minted;
    const counter = Number.parseInt(digits, 16);
    const page = Math.floor(counter / MINT_PAGE);
    const held = await this.ctx.db
      .query("mints")
      .withIndex("by_table_and_prefix_and_page", (q) =>
        q.eq("table", row.table).eq("prefix", prefix).eq("page", page),
      )
      .unique();
    if (held === null)
      await this.ctx.db.insert("mints", {
        table: row.table,
        prefix,
        page,
        rows: [{ counter, rowId: row.id }],
      });
    else
      await this.ctx.db.patch("mints", held._id, {
        rows: [...held.rows, { counter, rowId: row.id }],
      });
  }

  /**
   * Each row's lineage id: the id the replica that inserted it minted, or its hosted id for a row
   * no replica inserted.
   */
  async lineageOf(rows: readonly { table: string; id: string }[]): Promise<string[]> {
    return await Promise.all(
      rows.map(async ({ table, id }) => {
        const insertion = await this.ctx.db
          .query("insertions")
          .withIndex("by_table_and_rowid", (q) => q.eq("table", table).eq("rowId", id))
          .unique();
        return insertion?.lineage ?? id;
      }),
    );
  }

  /**
   * The hosted id each lineage id names, or `null` for one no replay has inserted yet. A replica
   * mints its ids as its table, one random prefix and a counter, and each insert of one files its
   * row in the `mints` page of its counter: a value naming a thousand rows reads a page per 32
   * counters, not a row each. An id no page holds is looked up by itself.
   */
  async hostedOf(rows: readonly { table: string; lineage: string }[]): Promise<(string | null)[]> {
    const found = new Map<string, string>();
    const prefixes = new Map<string, { table: string; prefix: string; pages: Set<number> }>();
    for (const { table, lineage } of rows) {
      const minted = MINTED.exec(lineage);
      if (minted === null) continue;
      const [, prefix, digits] = minted;
      const key = `${table}\u0000${prefix}`;
      const held = prefixes.get(key) ?? { table, prefix, pages: new Set<number>() };
      held.pages.add(Math.floor(Number.parseInt(digits, 16) / MINT_PAGE));
      prefixes.set(key, held);
    }
    const file = (table: string, prefix: string, held: Doc<"mints"> | null) => {
      for (const { counter, rowId } of held?.rows ?? [])
        found.set(`${table}\u0000${prefix}${counter.toString(16).padStart(16, "0")}`, rowId);
    };
    // A prefix's pages are read as one range when they lie close together, else one by one.
    await Promise.all(
      [...prefixes.values()].map(async ({ table, prefix, pages }) => {
        const [first, last] = [Math.min(...pages), Math.max(...pages)];
        const index = this.ctx.db
          .query("mints")
          .withIndex("by_table_and_prefix_and_page", (q) =>
            q.eq("table", table).eq("prefix", prefix).gte("page", first).lte("page", last),
          );
        if (last - first < 2 * pages.size + 2) {
          for (const held of await index.collect()) file(table, prefix, held);
          return;
        }
        await Promise.all(
          [...pages].map(async (page) => {
            const held = await this.ctx.db
              .query("mints")
              .withIndex("by_table_and_prefix_and_page", (q) =>
                q.eq("table", table).eq("prefix", prefix).eq("page", page),
              )
              .unique();
            file(table, prefix, held);
          }),
        );
      }),
    );
    await Promise.all(
      rows
        .filter(({ table, lineage }) => !found.has(`${table}\u0000${lineage}`))
        .map(async ({ table, lineage }) => {
          const insertion = await this.ctx.db
            .query("insertions")
            .withIndex("by_table_and_lineage", (q) => q.eq("table", table).eq("lineage", lineage))
            .unique();
          if (insertion !== null) found.set(`${table}\u0000${lineage}`, insertion.rowId);
        }),
    );
    return rows.map(({ table, lineage }) => found.get(`${table}\u0000${lineage}`) ?? null);
  }

  /** The provisional key a replica-inserted row's field is canonical under, or `undefined`. */
  async #provisional(at: Address): Promise<string | undefined> {
    const insertion = await this.ctx.db
      .query("insertions")
      .withIndex("by_table_and_rowid", (q) => q.eq("table", at.table).eq("rowId", at.rowId))
      .unique();
    if (insertion === null) return undefined;
    const provisional = await provisionalKey(
      unhex(insertion.identityKey),
      insertion.mutationId,
      insertion.ordinal,
      at.table,
      at.field,
    );
    return await lineageKey({ kind: "provisional", digest: unhex(provisional.slice(3)) });
  }

  /** Whether the field's lineage was ever recorded. */
  async recorded(at: Address): Promise<boolean> {
    return (await this.#lineage(at)).prior !== null;
  }

  /**
   * Record the field's durable identity: its final key, and the provisional key a replica named
   * it by before the row it belongs to was inserted.
   */
  async lineage(this: Fields<MutationCtx>, at: Address, settlement?: Settlement): Promise<void> {
    const { table, rowId, field } = at;
    const { finalKey, prior } = await this.#lineage(at);
    const insert = settlement?.inserts.find((row) => row.table === table && row.id === rowId);
    const key = (await this.#provisional(at)) ?? finalKey;
    if (prior) {
      if (insert !== undefined && prior.key !== key)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "merge field lineage cannot be rebound.");
      return;
    }
    const aliased = await this.ctx.db
      .query("lineages")
      .withIndex("by_key", (q) => q.eq("key", key))
      .unique();
    if (aliased)
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        "merge provisional lineage already resolves to another field.",
      );
    await this.ctx.db.insert("lineages", { key, finalKey, table, rowId, field });
  }
}
