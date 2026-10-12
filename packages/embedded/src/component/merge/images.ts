import { WIRE_BLOB_CHUNK_BYTES } from "../../contract/generated";
import { hostedError } from "../../lib/error";
import { Reference } from "../../lib/reference";
import { Hasher } from "../../lib/digest";
import { Domain } from "../../lib/domain";
import { ClockTrie, type ContextLeaf } from "../../merge/clock";
import { binary, buffer, groupAt, unbinary, unbuffer } from "../../merge/identity";
import type { internal } from "../_generated/api";
import { Blobs, CHUNK_SLICE } from "../blob";
import { IMAGE_FLOOR_BYTES, IMAGE_SLICE_BYTES, IMAGE_SLICE_PAGES } from "../bounds";
import { Retention } from "../retention";
import type { Doc, Id, MutationCtx } from "../server";
import { Arena } from "./arena";
import { Image, type Resume } from "./image";
import { Lookup } from "./lookup";
import { Tree, type TreeRead } from "./tree";

const STEP = Reference.make<typeof internal.protocol.image>("protocol:image");

type Build = Doc<"images">;
type Checkpoint = Doc<"checkpoints">;
/** What one step has read and encoded, which decides when it stops. */
type Spent = { bytes: number; pages: number; taken: number };

/**
 * A field's state images, each written as a sequence of bounded steps. A build pins the checkpoint
 * it is for (its commit, clock and values root), and each step walks a slice of what stood there:
 * first the clock, a page at a time, with each fact's context and that context's trie filed once;
 * then the arena's values index at the pinned root, a slice of entries at a time, stopping inside
 * an entry between its operations or pieces. Each step
 * appends what it encoded to the blob in whole chunks, carrying the SHA-256 state over them and
 * the bytes past the last, so the image's digest is known once its last step writes the rest, and
 * that step publishes it onto the field's checkpoint. A build whose root was collected, or whose
 * field moved to a newer image, is abandoned. Whichever way it ends, its marks, and an abandoned
 * build's chunks, are cleared in slices before its row goes, so a field holds one build at a time.
 * Every step reschedules the next (the build's row is the pass marker), and costs its slice.
 */
export class Images {
  constructor(private readonly ctx: MutationCtx) {}

  /**
   * Whether a checkpoint of `bytes` of history is due a new state image: it has none, or it has
   * folded at least that image's size and {@link IMAGE_FLOOR_BYTES} since, so writing images costs
   * the history once over and a pull reads at most that much history past one.
   */
  static due(this: void, checkpoint: { bytes: number; image?: Checkpoint["image"] }): boolean {
    const { image } = checkpoint;
    return (
      image === undefined ||
      checkpoint.bytes - image.logBytes >= Math.max(IMAGE_FLOOR_BYTES, image.bytes)
    );
  }

  /** Start a build of the image of the checkpoint `pin` names, unless the field has one running. */
  async start(
    field: Doc<"fields">,
    pin: {
      lineage: Uint8Array;
      through: Build["through"];
      logBytes: number;
      clock: ArrayBuffer;
      values: string;
    },
  ): Promise<void> {
    if ((await this.#build(field._id)) !== null) return;
    await this.ctx.db.insert("images", {
      fieldId: field._id,
      lineage: pin.lineage.slice().buffer,
      through: pin.through,
      logBytes: pin.logBytes,
      clock: pin.clock,
      values: buffer(pin.values),
      blobId: await new Blobs(this.ctx).create(),
      phase: "clock",
      // The head first, then the clock from its root.
      stack: ["r", "h"].map(buffer),
      digest: new Hasher(Domain.IMAGE).state.slice().buffer,
      chunks: 0,
      tail: new ArrayBuffer(0),
      drop: false,
    });
    await this.ctx.scheduler.runAfter(0, STEP, { fieldId: field._id });
  }

  /** One bounded step of the field's build, which schedules the next until the build is gone. */
  async step(fieldId: Id<"fields">): Promise<void> {
    const build = await this.#build(fieldId);
    if (build === null) return;
    if (build.phase === "clear") {
      await this.#clear(build);
      return;
    }
    const through = Images.#committed(build.through);
    const checkpoint = await this.#standing(build, through);
    if (checkpoint === undefined) {
      await this.#end(build, true);
      return;
    }
    const spent: Spent = { bytes: 0, pages: 0, taken: 0 };
    const out: Uint8Array[] = [];
    let { phase, within } = build;
    let after =
      build.after === undefined
        ? undefined
        : { leaf: unbuffer(build.after.leaf), key: unbuffer(build.after.key) };
    const stack = build.stack.map(unbuffer);
    if (phase === "clock") {
      for (let item = stack.pop(); item !== undefined; item = stack.pop()) {
        out.push(...(await this.#open(build, item, stack, spent)));
        spent.taken += 1;
        if (Images.#full(spent)) break;
      }
      if (stack.length === 0) phase = "values";
    }
    let done = false;
    if (phase === "values" && !Images.#full(spent)) {
      const read = Images.#counted(new Arena(this.ctx).pinned(fieldId, "values", through), spent);
      const values = unbuffer(build.values);
      const pieces = new Lookup(values, read);
      const walked = await Tree.walk(
        values,
        after,
        async (key, payload) => {
          const from = within ?? { held: 0, piece: 0 };
          within = undefined;
          const units = Image.entry(key, payload, from, async (piece) => await pieces.get(piece));
          for (let at: Resume = from; ;) {
            if (Images.#full(spent)) {
              within = at;
              return false;
            }
            const unit = await units.next();
            if (unit.done === true) break;
            out.push(unit.value.bytes);
            spent.bytes += unit.value.bytes.length;
            spent.taken += 1;
            if (unit.value.next === undefined) break;
            at = unit.value.next;
          }
          spent.taken += 1;
          return true;
        },
        read,
      );
      if (walked.at !== undefined) after = walked.at;
      if (walked.done) {
        out.push(Image.end);
        done = true;
      }
    }
    const written = await this.#append(build, out);
    if (done) {
      await this.#seal(build, checkpoint, through, written);
      return;
    }
    await this.ctx.db.patch("images", build._id, {
      phase,
      stack: stack.map(buffer),
      ...(after === undefined
        ? {}
        : { after: { leaf: buffer(after.leaf), key: buffer(after.key) } }),
      within,
      digest: written.hash.state.slice().buffer,
      chunks: written.chunks,
      tail: written.tail.slice().buffer,
    });
    await this.ctx.scheduler.runAfter(0, STEP, { fieldId });
  }

  async #build(fieldId: Id<"fields">): Promise<Build | null> {
    return await this.ctx.db
      .query("images")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", fieldId))
      .unique();
  }

  /** A step stops once it has taken something and spent its slice of bytes or reads. */
  static #full(this: void, spent: Spent): boolean {
    return (
      spent.taken > 0 && (spent.bytes >= IMAGE_SLICE_BYTES || spent.pages >= IMAGE_SLICE_PAGES)
    );
  }

  /** The pinned commit, which a step reads after the push that pinned it committed. */
  static #committed(this: void, cursor: Build["through"]): bigint {
    if (typeof cursor === "bigint") return cursor;
    throw hostedError(
      "EMBEDDED_INVARIANT",
      "An image build is stepped inside the push that pinned it.",
    );
  }

  /**
   * The field's newest checkpoint while the build still stands: its field attached, no image at or
   * past its commit published, and its root kept, so every page it reads is still held.
   */
  async #standing(build: Build, through: bigint): Promise<Checkpoint | undefined> {
    const field = await this.ctx.db.get("fields", build.fieldId);
    if (field === null || field.detached) return undefined;
    const [checkpoint] = await this.ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", build.fieldId))
      .order("desc")
      .take(1);
    if (checkpoint === undefined) return undefined;
    const published = checkpoint.image?.through;
    if (published !== undefined && Images.#committed(published) >= through) return undefined;
    const root = await this.ctx.db
      .query("roots")
      .withIndex("by_fieldid_and_through", (q) =>
        q.eq("fieldId", build.fieldId).eq("through", through),
      )
      .first();
    return root === null ? undefined : checkpoint;
  }

  /** `read`, counting each page it reads against the step's slice. */
  static #counted(this: void, read: TreeRead, spent: Spent): TreeRead {
    return async (ranges) => {
      spent.pages += ranges.length;
      return await read(ranges);
    };
  }

  /**
   * Open one item of the clock walk, returning the records it encodes and pushing what it finds
   * beneath: `h` the image's head, `r` the pinned clock's root, `c` a page of the clock, `x` a
   * context, `n` a page of a context's trie.
   */
  async #open(build: Build, item: string, stack: string[], spent: Spent): Promise<Uint8Array[]> {
    const key = item.slice(1);
    const encoded: Uint8Array[] = [];
    switch (item[0]) {
      case "h":
        encoded.push(Image.head(new Uint8Array(build.lineage)));
        break;
      case "r": {
        const head = ClockTrie.head(new Uint8Array(build.clock));
        if (head.leaf !== undefined) encoded.push(await this.#fact(build, head.leaf, stack, spent));
        if (head.page !== undefined) stack.push(`c${head.page}`);
        break;
      }
      case "c": {
        const { leaves, pages } = ClockTrie.page(key, await this.#page(build, key, spent));
        for (const page of pages) stack.push(`c${page}`);
        for (const leaf of leaves) encoded.push(await this.#fact(build, leaf, stack, spent));
        break;
      }
      case "x": {
        spent.pages += 1;
        const row = await this.ctx.db
          .query("contexts")
          .withIndex("by_fieldid_and_root", (q) =>
            q.eq("fieldId", build.fieldId).eq("root", buffer(key)),
          )
          .unique();
        if (row === null)
          throw hostedError("EMBEDDED_INVARIANT", "A placed group's context is not stored.");
        const summary = new Uint8Array(row.trie);
        encoded.push(Image.context(unbinary(key), summary));
        const head = ClockTrie.head(summary);
        if (head.page !== undefined) await this.#mark(build, `n${head.page}`, stack, spent);
        break;
      }
      case "n": {
        const { bodies, pages } = ClockTrie.page(key, await this.#page(build, key, spent));
        for (const body of bodies) encoded.push(Image.node(body));
        for (const page of pages) await this.#mark(build, `n${page}`, stack, spent);
        break;
      }
      default:
        throw hostedError("EMBEDDED_INVARIANT", "An image build's walk holds an unknown item.");
    }
    for (const record of encoded) spent.bytes += record.length;
    return encoded;
  }

  /** A clock page's stored bytes. */
  async #page(build: Build, key: string, spent: Spent): Promise<Uint8Array> {
    spent.pages += 1;
    const row = await this.ctx.db
      .query("clockNodes")
      .withIndex("by_fieldid_and_key", (q) => q.eq("fieldId", build.fieldId).eq("key", buffer(key)))
      .first();
    if (row === null)
      throw hostedError("EMBEDDED_INVARIANT", "A field's clock page is not stored.");
    return new Uint8Array(row.body);
  }

  /** The fact of an actor's latest group, its context pushed to file unless it is filed already. */
  async #fact(build: Build, leaf: ContextLeaf, stack: string[], spent: Spent): Promise<Uint8Array> {
    spent.pages += 1;
    const group = await this.ctx.db
      .query("groups")
      .withIndex("by_fieldid_and_groupid", (q) =>
        q
          .eq("fieldId", build.fieldId)
          .eq("groupId", buffer(groupAt(binary(leaf.actor), leaf.counter))),
      )
      .unique();
    const root = group?.root;
    if (root === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "A placed group's row names no context root.");
    await this.#mark(build, `x${unbuffer(root)}`, stack, spent);
    return Image.fact({ ...leaf, cut: new Uint8Array(root) });
  }

  /**
   * Push `item` unless this build marked it already: contexts and their trie pages are shared, so
   * an image files each once, and a page once marked has its whole subtree pushed with it.
   */
  async #mark(build: Build, item: string, stack: string[], spent: Spent): Promise<void> {
    spent.pages += 1;
    const marked = await this.ctx.db
      .query("imageMarks")
      .withIndex("by_imageid_and_key", (q) => q.eq("imageId", build._id).eq("key", buffer(item)))
      .first();
    if (marked !== null) return;
    await this.ctx.db.insert("imageMarks", { imageId: build._id, key: buffer(item) });
    stack.push(item);
  }

  /**
   * Append `out` to the blob after the bytes the build carries: every whole chunk written and
   * absorbed into the digest, the rest carried to the next step. A chunk is a whole number of
   * SHA-256 blocks, so the digest state between steps is its eight words.
   */
  async #append(
    build: Build,
    out: readonly Uint8Array[],
  ): Promise<{ hash: Hasher; chunks: number; tail: Uint8Array }> {
    const bytes = Image.join([new Uint8Array(build.tail), ...out]);
    const hash = Hasher.resume(
      Domain.IMAGE,
      new Uint8Array(build.digest),
      build.chunks * WIRE_BLOB_CHUNK_BYTES,
    );
    const blobs = new Blobs(this.ctx);
    let { chunks } = build;
    let at = 0;
    for (; bytes.length - at >= WIRE_BLOB_CHUNK_BYTES; at += WIRE_BLOB_CHUNK_BYTES) {
      const chunk = bytes.slice(at, at + WIRE_BLOB_CHUNK_BYTES);
      hash.fixed(chunk);
      await blobs.write(build.blobId, chunks, chunk.buffer);
      chunks += 1;
    }
    return { hash, chunks, tail: bytes.subarray(at) };
  }

  /**
   * Write the image's last chunk and publish it onto the field's newest checkpoint, which every
   * later push carries forward: named by its digest, at the pinned commit. The image it replaces
   * is released, its chunks past one slice left to the orphan sweep, and the log below the new
   * cut becomes collectable.
   */
  async #seal(
    build: Build,
    checkpoint: Checkpoint,
    through: bigint,
    written: { hash: Hasher; chunks: number; tail: Uint8Array },
  ): Promise<void> {
    const blobs = new Blobs(this.ctx);
    let { chunks } = written;
    const bytes = chunks * WIRE_BLOB_CHUNK_BYTES + written.tail.length;
    const hash = written.hash.fixed(written.tail).finish().slice().buffer;
    if (written.tail.length > 0) {
      await blobs.write(build.blobId, chunks, written.tail.slice().buffer);
      chunks += 1;
    }
    const blobId = await blobs.seal(build.blobId, { hash, bytes, chunks });
    if (blobId === null) {
      await this.#end(build, true);
      return;
    }
    await this.ctx.db.patch("checkpoints", checkpoint._id, {
      imageBlobId: blobId,
      image: { bytes, hash, through, logBytes: build.logBytes },
    });
    const previous = checkpoint.imageBlobId;
    if (previous !== undefined && previous !== blobId)
      await blobs.remove(previous, checkpoint._id, CHUNK_SLICE);
    await new Retention(this.ctx).schedule(build.fieldId);
    await this.#end(build, blobId !== build.blobId);
  }

  /** End the build: what is left is clearing its marks, and its blob too when `drop`. */
  async #end(build: Build, drop: boolean): Promise<void> {
    await this.ctx.db.patch("images", build._id, {
      phase: "clear",
      stack: [],
      tail: new ArrayBuffer(0),
      drop,
    });
    await this.ctx.scheduler.runAfter(0, STEP, { fieldId: build.fieldId });
  }

  /** One slice of an ended build's clearing; its row goes once nothing of it is left. */
  async #clear(build: Build): Promise<void> {
    const marks = await this.ctx.db
      .query("imageMarks")
      .withIndex("by_imageid_and_key", (q) => q.eq("imageId", build._id))
      .take(IMAGE_SLICE_PAGES + 1);
    for (const mark of marks.slice(0, IMAGE_SLICE_PAGES))
      await this.ctx.db.delete("imageMarks", mark._id);
    let done = marks.length <= IMAGE_SLICE_PAGES;
    if (done && build.drop)
      done = (await new Blobs(this.ctx).remove(build.blobId, null, CHUNK_SLICE)).isDone;
    if (!done) {
      await this.ctx.scheduler.runAfter(0, STEP, { fieldId: build.fieldId });
      return;
    }
    await this.ctx.db.delete("images", build._id);
  }
}
