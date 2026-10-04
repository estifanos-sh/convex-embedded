import { WIRE_BLOB_CHUNK_BYTES, WIRE_CHECKPOINT_MAX_BYTES } from "../../contract/generated";
import { Reference } from "../../lib/reference";
import { Clock, ClockTrie, type Context, Paths } from "../../merge/clock";
import { Checkpoint as Frames, type Frame, Update } from "../../merge/frame";
import { hex, identityKeyOf, lineageKey, provisionalKey, unhex } from "../../merge/identity";
import { Refusal } from "../../merge/refusal";
import { bytesHash } from "../../lib/hash";
import { Sha256 } from "../../lib/sha";
import { Blobs } from "../blob";
import type { internal } from "../_generated/api";
import { Arena, type ArenaFold, type Fresh, type Placement } from "./arena";
import { Image, type Fact, type Filed } from "./image";
import { Nodes } from "./nodes";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import {
  IMAGE_FLOOR_BYTES,
  MAX_MERGE_FIELDS_PER_ROW,
  MAX_SOURCE_BYTES,
  MAX_SOURCE_CHECKPOINT_CHUNKS,
  MAX_SOURCE_EFFECTS,
} from "../bounds";
import { read as readTime } from "../time";
import { Retention } from "../retention";
import { Effects } from "./effect";
import { FieldEngine, type MergeKind } from "./engine";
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
  /** The tail's effects and their bytes, as a read's budget counts them. */
  readonly effects: number;
  readonly bytes: number;
}

/**
 * The collaborative fields of the application's rows, one row per field and epoch, with the
 * folded checkpoint each epoch stands on and the lineage that names a field across its epochs.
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

  /** Whether the field holds any causal state in its epoch: a checkpoint, or one placed group. */
  async occupied(field: Field): Promise<boolean> {
    const [checkpoint, group] = await Promise.all([
      this.checkpoint(field),
      this.ctx.db
        .query("groups")
        .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
          q.eq("fieldId", field._id).eq("epoch", field.epoch),
        )
        .first(),
    ]);
    return checkpoint !== undefined || group !== null;
  }

  /** The checkpoint furthest along the field's epoch, or `undefined` before its first fold. */
  async checkpoint(field: Field): Promise<Checkpoint | undefined> {
    const [checkpoint] = await this.ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        q.eq("fieldId", field._id).eq("epoch", field.epoch),
      )
      .order("desc")
      .take(1);
    return checkpoint;
  }

  /**
   * A checkpoint as the wire carries it: its state image when it has one, named by the image's
   * blob, which never changes, so a replica paging it reads one image or is told it is stale.
   */
  static manifest(this: void, checkpoint: Checkpoint) {
    const image = checkpoint.image;
    if (image !== undefined && checkpoint.imageBlobId !== undefined) {
      return {
        id: checkpoint.imageBlobId,
        epoch: checkpoint.epoch,
        bytes: image.bytes,
        hash: image.hash,
        ...(image.through === undefined ? {} : { throughCursor: Effects.encode(image.through) }),
      };
    }
    return {
      id: checkpoint._id,
      epoch: checkpoint.epoch,
      bytes: checkpoint.bytes,
      hash: checkpoint.hash,
      ...(checkpoint.throughCursor === undefined
        ? {}
        : { throughCursor: Effects.encode(checkpoint.throughCursor) }),
    };
  }

  /**
   * The field's state folded into one engine — its checkpoint restored with the clock it was
   * folded with, then every effect since — under one transaction's bounds.
   */
  async fold(field: Field) {
    const checkpoint = await this.checkpoint(field);
    const [source, tail] = await Promise.all([
      checkpoint === undefined
        ? []
        : new Blobs(this.ctx).chunks(checkpoint.blobId, MAX_SOURCE_CHECKPOINT_CHUNKS),
      new Effects(this.ctx).tail(field, checkpoint?.throughCursor, MAX_SOURCE_EFFECTS + 1),
    ]);
    if (source === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "merge field checkpoint exceeds its bounded source.");
    if (tail.length > MAX_SOURCE_EFFECTS) {
      throw hostedError("EMBEDDED_INVARIANT", "merge field tail exceeds its bounded source.");
    }
    const bytes =
      (checkpoint?.bytes ?? 0) + tail.reduce((total, effect) => total + effect.bytes.byteLength, 0);
    if (bytes > MAX_SOURCE_BYTES)
      throw hostedError("EMBEDDED_INVARIANT", "merge field bytes exceed its bounded source.");
    const engine = new FieldEngine(BigInt(field.epoch), unhex(await this.canonical(field)));
    if (checkpoint !== undefined) {
      try {
        engine.importCheckpoint(Blobs.join(source), checkpoint.clock);
      } catch (error) {
        // The deployment wrote this checkpoint itself, so bytes that do not decode are its bug.
        if (!(error instanceof Refusal)) throw error;
        throw hostedError("EMBEDDED_INVARIANT", `merge checkpoint does not decode: ${error.code}.`);
      }
    }
    for (const effect of tail) engine.replay(effect.bytes);
    return { engine, checkpoint, tail: tail.length, bytes };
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
    return {
      checkpoint,
      frames,
      heights,
      bytes,
      effects: tail.length,
    };
  }

  /** Each frame's group at the height its row records it placed at. */
  static #placed(
    frames: readonly Frame[],
    heights: ReadonlyMap<string, bigint>,
  ): { readonly group: Frame["group"]; readonly epoch: bigint; readonly height: bigint }[] {
    return frames.map(({ group, epoch }) => {
      const height = heights.get(group.id);
      if (height === undefined)
        throw hostedError("EMBEDDED_INVARIANT", "merge tail names a group with no placement.");
      return { group, epoch, height };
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
    if (checkpoint === undefined && frames.length === 0)
      return new Clock(BigInt(field.epoch), lineage);
    const stored = Clock.extend(checkpoint?.clock, lineage, Fields.#placed(frames, heights));
    const clock = Clock.decode(stored, lineage, []);
    if (!clock.usable)
      throw hostedError("EMBEDDED_INVARIANT", "A field's clock holds an actor that is not one.");
    return clock;
  }

  /**
   * A slice of a field's tail folded onto its checkpoint, off the push path. A push only appends
   * and schedules a fold; the fold reads the checkpoint row, its blob's last chunk, and at most
   * {@link FOLD_OPERATIONS} of the tail at one snapshot, and writes through a mutation that reads
   * nothing a push writes, so neither conflicts with the other. A fold another fold overtook
   * writes nothing; `more` says the tail runs past the slice.
   *
   * A checkpoint is its frames in delivery order, so the folded one is the checkpoint's bytes
   * followed by the frames the slice placed first: the fold decodes the slice alone and rewrites
   * only the blob's last chunk. Its clock is the stored clock carried over those frames. `null`
   * when nothing is due to fold.
   */
  async foldRead(fieldId: Id<"fields">, epoch: number) {
    const field = await this.ctx.db.get("fields", fieldId);
    if (!field || field.detached || field.epoch !== epoch) return null;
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
    const appended = new Frames(frames).encode();
    const bytes = (checkpoint?.bytes ?? 0) + appended.length;
    if (bytes === 0 || bytes > WIRE_CHECKPOINT_MAX_BYTES) return null;
    const clock = Clock.extend(
      checkpoint?.clock,
      unhex(await this.canonical(field)),
      Fields.#placed(frames, heights),
    );
    const blob =
      checkpoint === undefined ? null : await this.ctx.db.get("blobs", checkpoint.blobId);
    if (checkpoint !== undefined && !blob)
      throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint blob is unavailable.");
    const from = blob ? blob.chunks - 1 : 0;
    const [chunk] = blob ? await new Blobs(this.ctx).slice(blob, from, from + 1) : [];
    if (blob && !chunk)
      throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint blob is incomplete.");
    const state = blob && (blob.state ?? (await this.#state(blob._id, from)));
    // The resumed digest covers only what this fold reads, so the chunk and the state it resumes
    // from are checked against the digest the checkpoint was published under before they extend it.
    if (
      blob &&
      chunk &&
      state &&
      (blob.hash !== checkpoint?.hash ||
        hex(
          new Sha256(new Uint8Array(state), from * WIRE_BLOB_CHUNK_BYTES).finish(
            new Uint8Array(chunk.bytes),
          ),
        ) !== blob.hash)
    ) {
      throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint blob does not match its digest.");
    }
    const rest = new Uint8Array((chunk?.bytes.byteLength ?? 0) + appended.length);
    if (chunk) rest.set(new Uint8Array(chunk.bytes));
    rest.set(appended, rest.length - appended.length);
    const arena = await new Arena(this.ctx).fold(field, checkpoint, frames, heights, clock);
    return {
      arena,
      stood: checkpoint?.arena ?? null,
      base: blob && state ? { blobId: blob._id, from, state } : null,
      rest: rest.buffer,
      clock,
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
   * The SHA-256 state over a blob's first `from` chunks, for a blob stored without it: derived
   * once, by the fold that first extends the blob, which stores the state its append resumes to.
   */
  async #state(blobId: Id<"blobs">, from: number): Promise<ArrayBuffer> {
    const chunks = (await new Blobs(this.ctx).chunks(blobId, MAX_SOURCE_CHECKPOINT_CHUNKS)) ?? [];
    if (chunks.length <= from)
      throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint blob is incomplete.");
    const digest = new Sha256();
    for (const chunk of chunks.slice(0, from)) digest.absorb(new Uint8Array(chunk.bytes));
    return digest.state.slice().buffer;
  }

  /**
   * The field as one checkpoint's bytes — its checkpoint followed by the frames its tail placed
   * first, exactly as a fold would write it — without decoding the checkpoint; `null` when empty
   * or past the wire bound.
   */
  async snapshot(field: Field): Promise<ArrayBuffer | null> {
    const checkpoint = await this.checkpoint(field);
    const after = checkpoint?.throughCursor;
    const [chunks, tail] = await Promise.all([
      checkpoint === undefined
        ? []
        : new Blobs(this.ctx).chunks(checkpoint.blobId, MAX_SOURCE_CHECKPOINT_CHUNKS),
      new Effects(this.ctx).tail(field, after, MAX_SOURCE_EFFECTS + 1),
    ]);
    if (chunks === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "merge field checkpoint exceeds its bounded source.");
    if (tail.length > MAX_SOURCE_EFFECTS) {
      throw hostedError("EMBEDDED_INVARIANT", "merge field tail exceeds its bounded source.");
    }
    const decoded = tail.map((effect) => ({
      effectId: effect.effectId,
      frames: Update.decode(new Uint8Array(effect.bytes)).frames,
    }));
    const through = tail.at(-1)?.appendCursor;
    const appended = new Frames(
      (
        await this.#appended(
          field,
          after,
          typeof through === "bigint" ? through : undefined,
          decoded,
        )
      ).frames,
    ).encode();
    const base = new Uint8Array(Blobs.join(chunks));
    if (checkpoint !== undefined && (await bytesHash(base)) !== checkpoint.hash) {
      throw hostedError("EMBEDDED_INVARIANT", "merge checkpoint blob does not match its digest.");
    }
    if (base.length + appended.length === 0) return null;
    if (base.length + appended.length > WIRE_CHECKPOINT_MAX_BYTES) return null;
    const bytes = new Uint8Array(base.length + appended.length);
    bytes.set(base);
    bytes.set(appended, base.length);
    return bytes.buffer;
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
      .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) => {
        const range = q.eq("fieldId", field._id).eq("epoch", field.epoch);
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
        .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
          q.eq("fieldId", field._id).eq("epoch", field.epoch).eq("groupId", id),
        )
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
   * Write the folded checkpoint over the one it read, unless another fold moved the field first or
   * a rebuild published an arena onto it since: whether it wrote.
   */
  async foldWrite(
    this: Fields<MutationCtx>,
    args: {
      fieldId: Id<"fields">;
      epoch: number;
      throughCursor: bigint;
      supersedes: Id<"checkpoints"> | null;
      from: number;
      chunks: Array<{ bytes: ArrayBuffer; hash: string }>;
      hash: string;
      state: ArrayBuffer;
      clock: ArrayBuffer;
      arena: ArenaFold;
      stood: Checkpoint["arena"] | null;
    },
  ): Promise<boolean> {
    const field = await this.ctx.db.get("fields", args.fieldId);
    if (!field || field.detached || field.epoch !== args.epoch) return false;
    const current = await this.checkpoint(field);
    if ((current?._id ?? null) !== args.supersedes) return false;
    if (!Arena.same(current?.arena, args.stood ?? undefined)) return false;
    const retention = new Retention(this.ctx);
    // A superseded checkpoint someone still reads stays, so its blob is shared, never rewritten.
    const kept = current !== undefined && (await retention.protects(current));
    const blobs = new Blobs(this.ctx);
    const blobId = await blobs.extend(
      current === undefined ? null : { blobId: current.blobId, holder: kept ? null : current._id },
      args,
    );
    if (blobId === null) return false;
    const arena = await new Arena(this.ctx).write(field, args.arena);
    const stopped =
      current?.arena !== undefined &&
      "build" in current.arena &&
      current.arena.values !== undefined &&
      arena !== undefined &&
      "build" in arena &&
      arena.values === undefined;
    const bytes =
      args.from * WIRE_BLOB_CHUNK_BYTES +
      args.chunks.reduce((total, chunk) => total + chunk.bytes.byteLength, 0);
    // A newer checkpoint stands on the same state image until the next one is written.
    const image =
      current?.imageBlobId === undefined || current.image === undefined
        ? {}
        : { imageBlobId: current.imageBlobId, image: current.image };
    // A restore's arena pages a build is still copying stay named until it has copied them.
    const restored =
      current?.restoredBlobId === undefined || current.restored === undefined
        ? {}
        : { restoredBlobId: current.restoredBlobId, restored: current.restored };
    await this.checkpointWrite(field, {
      throughCursor: args.throughCursor,
      blobId,
      bytes,
      hash: args.hash,
      clock: args.clock,
      ...(arena === undefined ? {} : { arena }),
      ...image,
      ...restored,
    });
    if (Fields.#due({ bytes, ...image })) {
      await this.ctx.scheduler.runAfter(0, IMAGE, { fieldId: field._id });
    }
    // It stays for collection to take once released, as do the values pages of an index that
    // stopped here.
    if (current && !kept) {
      const superseded = await this.ctx.db.get("blobs", current.blobId);
      await this.checkpointRemove(current, (superseded?.chunks ?? 0) + 2);
    }
    if (kept || stopped) await retention.schedule(field._id);
    return true;
  }

  /** One bounded step of the field's arena rebuild; a published arena leaves the old builds dead. */
  async build(this: Fields<MutationCtx>, fieldId: Id<"fields">): Promise<void> {
    const field = await this.ctx.db.get("fields", fieldId);
    const checkpoint = field === null ? undefined : await this.checkpoint(field);
    // A step reads and rewrites its pages in one mutation, where a fold spends two: half the budget.
    if (await new Arena(this.ctx).build(field, checkpoint, FOLD_OPERATIONS / 2)) {
      await new Retention(this.ctx).schedule(fieldId);
      await this.ctx.scheduler.runAfter(0, IMAGE, { fieldId });
    }
  }

  /**
   * Open a restored epoch on `bytes`, the restore's frames: its checkpoint, the arena those frames
   * build, folded in memory and filed for a build to copy without folding them again, and the
   * state image read off that arena, so a pull serves the restored field at once. Frames the
   * values index cannot keep leave the build to fold them.
   */
  async restore(
    this: Fields<MutationCtx>,
    field: Field,
    bytes: ArrayBuffer,
    hash: string,
    clock: ArrayBuffer,
  ): Promise<void> {
    const blobs = new Blobs(this.ctx);
    const blobId = await blobs.write(await Blobs.split(bytes), hash);
    if (blobId === null) throw hostedError("EMBEDDED_INVARIANT", "Revision blob is unavailable.");
    const placed = Arena.placed(Update.decode(new Uint8Array(bytes)).frames);
    const fresh = await Arena.fresh(placed, clock, new Nodes(this.ctx, field, new Paths()));
    const filed =
      fresh === undefined ? {} : await this.#filed(field, fresh, placed, bytes.byteLength);
    await this.checkpointWrite(field, { blobId, bytes: bytes.byteLength, hash, clock, ...filed });
    if (fresh !== undefined) await new Arena(this.ctx).schedule(field);
  }

  /**
   * File a restored arena's pages, and the state image read off them, as blobs its checkpoint
   * names: the image is each actor's latest placed group with the context it stood on.
   */
  async #filed(
    this: Fields<MutationCtx>,
    field: Field,
    fresh: Fresh,
    placed: readonly Placement[],
    frames: number,
  ) {
    const latest = new Map<string, Placement>();
    for (const each of placed) {
      const actor = hex(each.frame.actor);
      const held = latest.get(actor);
      if (held === undefined || held.frame.counter < each.frame.counter) latest.set(actor, each);
    }
    const bodies = new Map<string, Uint8Array>();
    const contexts: Filed[] = [];
    const facts: Fact[] = [];
    for (const { frame, height, context } of latest.values()) {
      const trie = context.trie();
      facts.push({ actor: frame.actor, counter: frame.counter, height, cut: unhex(frame.root) });
      if (!contexts.some(([root]) => hex(root) === frame.root))
        contexts.push([unhex(frame.root), trie.summary]);
      for (const [key, body] of trie.fresh(() => false)) bodies.set(key, body);
    }
    const blobs = new Blobs(this.ctx);
    const image = await Image.encode({
      epoch: BigInt(field.epoch),
      lineage: unhex(await this.canonical(field)),
      root: fresh.root.values,
      read: fresh.values,
      facts,
      contexts,
      nodes: [...bodies.values()],
    });
    const pages = Arena.file(fresh.pages);
    const write = async (bytes: Uint8Array) => {
      const buffer = bytes.slice().buffer;
      const hash = await bytesHash(buffer);
      const blobId = await blobs.write(await Blobs.split(buffer), hash);
      if (blobId === null)
        throw hostedError("EMBEDDED_INVARIANT", "A restored blob is unavailable.");
      return { blobId, hash };
    };
    const [imaged, filed] = [await write(image), await write(pages)];
    return {
      imageBlobId: imaged.blobId,
      image: { bytes: image.length, hash: imaged.hash, logBytes: frames },
      restoredBlobId: filed.blobId,
      restored: {
        bytes: pages.length,
        frames,
        groups: fresh.root.groups,
        values: fresh.root.values,
        causal: fresh.root.causal,
        count: fresh.root.count,
      },
    };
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
   * and the context it stood on, and those contexts' tries whole. A checkpoint whose arena cannot
   * answer (a rebuild in flight, a finding) gets none until it can; a group row naming no context
   * root leaves the field to its history.
   */
  async image(this: Fields<MutationCtx>, fieldId: Id<"fields">): Promise<void> {
    const field = await this.ctx.db.get("fields", fieldId);
    if (!field || field.detached) return;
    const checkpoint = await this.checkpoint(field);
    if (checkpoint === undefined || !Fields.#due(checkpoint)) return;
    const arena = checkpoint.arena;
    if (arena === undefined || !("build" in arena) || arena.values === undefined) return;
    const lineage = unhex(await this.canonical(field));
    const nodes = new Nodes(this.ctx, field, new Paths());
    const clock = Clock.decode(checkpoint.clock, lineage, []);
    const leaves = await nodes.run(() => [...clock.context.trie().leaves()]);
    const facts: Fact[] = [];
    const contexts: Filed[] = [];
    const bodies = new Map<string, Uint8Array>();
    for (const leaf of leaves) {
      const group = await this.ctx.db
        .query("groups")
        .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
          q
            .eq("fieldId", field._id)
            .eq("epoch", field.epoch)
            .eq("groupId", `${hex(leaf.actor)}:${leaf.counter}`),
        )
        .unique();
      const root = group?.root;
      if (root === undefined) return;
      facts.push({
        actor: leaf.actor,
        counter: leaf.counter,
        height: leaf.height,
        cut: unhex(root),
      });
      if (contexts.some(([held]) => hex(held) === root)) continue;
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
      contexts.push([unhex(root), summary]);
      for (const [key, body] of trie.bodies()) bodies.set(key, body);
    }
    const bytes = await Image.encode({
      epoch: BigInt(field.epoch),
      lineage,
      root: arena.values,
      read: new Arena(this.ctx).read(field._id, arena.build, "values"),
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
  }

  async create(
    this: Fields<MutationCtx>,
    at: Address,
    kind: MergeKind,
    epoch: number,
    { slots = false }: { readonly slots?: boolean } = {},
  ): Promise<Field> {
    const id = await this.ctx.db.insert("fields", {
      table: at.table,
      rowId: at.rowId,
      field: at.field,
      kind,
      epoch,
      detached: false,
      ...(slots ? { slotsEpoch: epoch } : {}),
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

  checkpointWrite(
    this: Fields<MutationCtx>,
    field: Field,
    checkpoint: {
      throughCursor?: bigint;
      blobId: Id<"blobs">;
      bytes: number;
      hash: string;
      clock: ArrayBuffer;
      arena?: Checkpoint["arena"];
      imageBlobId?: Id<"blobs">;
      image?: Checkpoint["image"];
      restoredBlobId?: Id<"blobs">;
      restored?: Checkpoint["restored"];
    },
  ): Promise<Id<"checkpoints">> {
    const now = readTime();
    return this.ctx.db.insert("checkpoints", {
      fieldId: field._id,
      epoch: field.epoch,
      ...checkpoint,
      createdAt: now,
      updatedAt: now,
    });
  }

  /** Delete a checkpoint and, when nothing else holds its blob, the blob's chunks up to `limit` rows. */
  async checkpointRemove(
    this: Fields<MutationCtx>,
    checkpoint: Checkpoint,
    limit: number,
  ): Promise<{ deleted: number; isDone: boolean }> {
    const blobs = new Blobs(this.ctx);
    const released = await blobs.remove(checkpoint.blobId, checkpoint._id, limit);
    if (!released.isDone || released.deleted >= limit) return { ...released, isDone: false };
    let deleted = released.deleted;
    for (const named of [checkpoint.imageBlobId, checkpoint.restoredBlobId]) {
      if (named === undefined) continue;
      const released = await blobs.remove(named, checkpoint._id, limit - deleted);
      deleted += released.deleted;
      if (!released.isDone || deleted >= limit) return { deleted, isDone: false };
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

  /** The epoch a field's lineage stands at, or `undefined` for a field never seen. */
  async epoch(at: Address): Promise<number | undefined> {
    return (await this.#lineage(at)).prior?.epoch;
  }

  /**
   * Record the field's durable identity across its epochs: its final key, and the provisional key
   * a replica named it by before the row it belongs to was inserted.
   */
  async lineage(
    this: Fields<MutationCtx>,
    at: Address,
    epoch: number,
    settlement?: Settlement,
  ): Promise<void> {
    if (!Number.isSafeInteger(epoch) || epoch < 0)
      throw hostedError("EMBEDDED_INVARIANT", "merge lineage epoch is invalid.");
    const { table, rowId, field } = at;
    const { finalKey, prior } = await this.#lineage(at);
    const insert = settlement?.inserts.find((row) => row.table === table && row.id === rowId);
    const key = (await this.#provisional(at)) ?? finalKey;
    if (prior) {
      if (insert !== undefined && prior.key !== key)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "merge field lineage cannot be rebound.");
      if (epoch < prior.epoch)
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          "merge field lineage epoch cannot go backwards.",
        );
      if (epoch > prior.epoch) await this.ctx.db.patch("lineages", prior._id, { epoch });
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
    await this.ctx.db.insert("lineages", { key, finalKey, table, rowId, field, epoch });
  }
}
