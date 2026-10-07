import { hostedError } from "../lib/error";
import { Blobs } from "./blob";
import { Effects } from "./merge/effect";
import { Fields } from "./merge/field";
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
  async causal(request: FieldRequest & { cursor: string | null; limit?: number }) {
    const field = await this.#fields.read(request);
    if (!field || field.detached) return { kind: "stale" as const };
    const manifest = Fields.manifest(await this.#fields.checkpoint(field));
    const offered = manifest === undefined ? {} : { checkpoint: manifest };
    const after = this.#cursor(request.cursor);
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
    return { ...(await this.#effects.page(field, after, limit)), ...offered };
  }

  /**
   * A state image's chunks, then the effects past its cut: `cursor` names where the read is in
   * that sequence, and `null` starts it. The image is named by its blob, which never changes;
   * `stale` when it or its field has moved on.
   */
  async checkpoint(request: FieldRequest & { checkpointId: Id<"blobs">; cursor: string | null }) {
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
    if (image === null || !checkpoint || field._id !== checkpoint.fieldId || !manifest)
      return stale;
    const cursor = request.cursor ?? "chunks:0";
    if (cursor.startsWith("chunks:")) {
      const ordinal = Number(cursor.slice("chunks:".length));
      if (!Number.isSafeInteger(ordinal) || ordinal < 0)
        throw hostedError("EMBEDDED_INVALID_ARGUMENT", "merge checkpoint chunk cursor is invalid.");
      const blob = await this.ctx.db.get("blobs", image);
      if (blob === null) return stale;
      const page = await new Blobs(this.ctx).slice(
        blob,
        ordinal,
        ordinal + MAX_PULL_CHECKPOINT_CHUNKS + 1,
      );
      const chunks = page.slice(0, MAX_PULL_CHECKPOINT_CHUNKS);
      // Collection deletes a blob's row before any of its chunks, over as many slices as it
      // takes, so a slice that stops at a missing chunk is partly collected and reads as stale,
      // never torn.
      if (
        chunks.length !== Math.min(MAX_PULL_CHECKPOINT_CHUNKS, blob.chunks - ordinal) ||
        chunks.some((chunk, index) => chunk.ordinal !== ordinal + index)
      )
        return stale;
      return {
        checkpoint: manifest,
        chunks: chunks.map(({ ordinal, bytes, hash }) => ({ ordinal, bytes, hash })),
        effects: [],
        continueCursor:
          page.length > chunks.length
            ? `chunks:${ordinal + chunks.length}`
            : `effects:${manifest.throughCursor ?? ""}`,
        isDone: false,
      };
    }
    const after = cursor.startsWith("effects:") ? cursor.slice("effects:".length) : cursor;
    const floor = after === "" ? checkpoint.image?.through : this.#cursor(after);
    return {
      checkpoint: manifest,
      chunks: [],
      ...(await this.#effects.page(
        field,
        floor,
        MAX_PULL_MERGE_PAYLOADS,
        checkpoint.image ?? null,
      )),
    };
  }

  #cursor(cursor: string | null): bigint | undefined {
    if (cursor === null) return undefined;
    const parsed = Effects.decode(cursor);
    if (parsed === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", "merge cursor is not a commit timestamp.");
    return parsed;
  }
}
