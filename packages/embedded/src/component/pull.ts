import { hostedError } from "../lib/error";
import { Blobs } from "./blob";
import { Effects } from "./merge/effect";
import { Fields } from "./merge/field";
import type { ImageCursor } from "./model";
import type { Id, QueryCtx } from "./server";

type FieldRequest = { table: string; rowId: string; field: string };

const MAX_PULL_MERGE_PAYLOADS = 512;
const MAX_PULL_CHECKPOINT_CHUNKS = 16;

/** The history a replica pulls for a field its page disclosed. */
export class Pull {
  readonly #fields: Fields;
  readonly #effects: Effects;

  constructor(private readonly ctx: QueryCtx) {
    this.#fields = new Fields(ctx);
    this.#effects = new Effects(ctx);
  }

  /**
   * One page of a field's log past `cursor`, or `stale` when the field is gone or collected
   * there. Each answer offers the field's state image when it has one: a replica collection left
   * behind installs it, and one with a long tail to read may install it instead.
   */
  async causal(request: FieldRequest & { cursor: bigint | null; limit?: number }) {
    const field = await this.#fields.read(request);
    if (!field || field.detached) return { kind: "stale" as const };
    const newest = await this.#fields.checkpoint(field);
    const manifest = Fields.manifest(newest);
    const offered = manifest === undefined ? {} : { checkpoint: manifest };
    const after = request.cursor ?? undefined;
    const floor = await this.ctx.db
      .query("floors")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", field._id))
      .unique();
    if (floor !== null && (after === undefined || after < floor.through))
      return { kind: "stale" as const, ...offered };
    const limit = Math.min(
      MAX_PULL_MERGE_PAYLOADS,
      Math.max(1, request.limit ?? MAX_PULL_MERGE_PAYLOADS),
    );
    return {
      ...(await this.#effects.page(field, after, limit, Effects.standing(newest))),
      ...offered,
    };
  }

  /**
   * A state image's chunks, then the effects past its cut: `cursor` names where the read is in
   * that sequence, and `null` starts it. A page that reads the image's last chunk carries the
   * effects past its cut too, so a small image and its tail are one answer. `chunks` and `limit`
   * bound what one page returns, a share of the read's budget. The image is named by its blob,
   * which never changes; `stale` when it or its field has moved on.
   */
  async checkpoint(
    request: FieldRequest & {
      checkpointId: Id<"blobs">;
      cursor: ImageCursor;
      chunks?: number;
      limit?: number;
    },
  ) {
    const field = await this.#fields.read(request);
    if (!field || field.detached) return { kind: "stale" as const };
    // An image that moved on is answered with the field's newest, which the reader pages instead.
    const newest = Fields.manifest(await this.#fields.checkpoint(field));
    const stale = { kind: "stale" as const, checkpoint: newest };
    const image = this.ctx.db.normalizeId("blobs", request.checkpointId);
    const checkpoint =
      image === null
        ? null
        : await this.ctx.db
            .query("checkpoints")
            .withIndex("by_imageblobid", (q) => q.eq("imageBlobId", image))
            .first();
    const manifest = checkpoint === null ? undefined : Fields.manifest(checkpoint);
    const standing = checkpoint?.image;
    if (image === null || !checkpoint || field._id !== checkpoint.fieldId || !manifest || !standing)
      return stale;
    const cursor = request.cursor ?? { chunk: 0 };
    const share = Math.min(
      MAX_PULL_CHECKPOINT_CHUNKS,
      Math.max(1, request.chunks ?? MAX_PULL_CHECKPOINT_CHUNKS),
    );
    const limit = Math.min(
      MAX_PULL_MERGE_PAYLOADS,
      Math.max(1, request.limit ?? MAX_PULL_MERGE_PAYLOADS),
    );
    if ("chunk" in cursor) {
      const ordinal = cursor.chunk;
      if (!Number.isSafeInteger(ordinal) || ordinal < 0)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "merge checkpoint chunk cursor is invalid.");
      const blob = await this.ctx.db.get("blobs", image);
      if (blob === null) return stale;
      const chunks = await new Blobs(this.ctx).slice(blob, ordinal, ordinal + share);
      // Collection deletes a blob's row before any of its chunks, over as many slices as it
      // takes, so a slice that stops at a missing chunk is partly collected and reads as stale,
      // never torn.
      if (
        chunks.length !== Math.min(share, blob.chunks - ordinal) ||
        chunks.some((chunk, index) => chunk.ordinal !== ordinal + index)
      )
        return stale;
      const wired = chunks.map(({ ordinal, bytes, hash }) => ({ ordinal, bytes, hash }));
      if (ordinal + chunks.length < blob.chunks)
        return {
          checkpoint: manifest,
          chunks: wired,
          effects: [],
          continueCursor: { chunk: ordinal + chunks.length },
          isDone: false,
        };
      const tail = await this.#effects.page(field, Fields.cut(standing), limit, {
        through: Fields.cut(standing),
      });
      return {
        checkpoint: manifest,
        chunks: wired,
        effects: tail.effects,
        continueCursor: tail.continueCursor === null ? null : { commit: tail.continueCursor },
        isDone: tail.isDone,
      };
    }
    const page = await this.#effects.page(field, cursor.commit, limit, {
      through: Fields.cut(standing),
    });
    return {
      checkpoint: manifest,
      chunks: [],
      effects: page.effects,
      continueCursor: page.continueCursor === null ? null : { commit: page.continueCursor },
      isDone: page.isDone,
    };
  }
}
