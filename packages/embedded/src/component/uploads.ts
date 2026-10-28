import { v, type Infer } from "convex/values";

import { hostedError } from "../lib/error";
import type { MutationCtx, QueryCtx } from "./server";
import type { Bind, Elsewhere } from "../../../../docs/spec/files/upload.yaml";

/**
 * A file a replay carries as one its device's run stored, as the upload its replica bound it to
 * reserved it: its digest, lowercase hex, and size.
 */
export const carriedValidator = v.object({
  storageId: v.string(),
  sha256: v.string(),
  size: v.number(),
});
export type Carried = Infer<typeof carriedValidator>;

/** The upload of one file a replica stored, as its identity names it. */
const uploadKey = {
  identity: v.string().optional(),
  replicaId: v.string(),
  localStorageId: v.string(),
};

export const reserveRequestValidator = v.object({
  ...uploadKey,
  sha256: v.string(),
  size: v.number(),
});

export const bindRequestValidator = v.object({
  ...uploadKey,
  storageId: v.string(),
  sha256: v.string(),
  size: v.number(),
  creationTime: v.number(),
});

type Key = Infer<typeof reserveRequestValidator>;

/**
 * Each replica's uploads, from the reservation an upload URL is issued against to the `_storage`
 * file bound to it. A bound reservation is the file's provenance: a reserve or a bind retried
 * after a lost answer reads it back rather than uploading again, and a replicated mutation that
 * deletes the file through `ctx.storage` forgets it. A component sees no delete outside it, so a
 * file deleted by any other function leaves its reservation, which answers a retry with the
 * deleted id as the lost answer would have ({@link Elsewhere}).
 */
export class Uploads {
  constructor(private readonly ctx: MutationCtx) {}

  /**
   * Reserve a file's upload: the file an earlier attempt bound to it, or `null` when the caller
   * may upload. A replica's upload lane moves one file at a time, so a new reservation retires
   * the replica's unbound one, and no replica holds more than one open.
   */
  async reserve(request: Infer<typeof reserveRequestValidator>): Promise<string | null> {
    const held = await this.held(request);
    if (held !== null) {
      if (held.sha256 !== request.sha256 || held.size !== request.size) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `Upload ${request.localStorageId} was reserved with another sha256 or size.`,
        );
      }
      return held.storageId ?? null;
    }
    const open = await this.ctx.db
      .query("uploads")
      .withIndex("by_identity_and_replicaid_and_storageid", (q) =>
        q
          .eq("identity", request.identity)
          .eq("replicaId", request.replicaId)
          .eq("storageId", undefined),
      )
      .first();
    if (open !== null) await this.ctx.db.delete("uploads", open._id);
    const { identity, ...upload } = request;
    await this.ctx.db.insert("uploads", {
      ...(identity === undefined ? {} : { identity }),
      ...upload,
    });
    return null;
  }

  /**
   * Bind the file an upload URL stored to its reservation, once the digest and size Convex
   * recorded for it are the ones reserved; other bytes are rejected for good, since the device
   * posts the bytes its store addresses by the digest it reserved ({@link Bind}). A reservation
   * binds one file, and a file one reservation; a retried bind answers the file already bound.
   */
  async bind(request: Infer<typeof bindRequestValidator>): Promise<string> {
    const held = await this.held(request);
    if (held === null) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Upload ${request.localStorageId} holds no reservation.`,
      );
    }
    if (held.storageId !== undefined) return held.storageId;
    if (held.sha256 !== request.sha256 || held.size !== request.size) {
      throw hostedError(
        "EMBEDDED_REJECTED",
        `The file uploaded for ${request.localStorageId} does not match the sha256 and size it reserved.`,
      );
    }
    // A file older than its reservation was not stored through the URL it issued. This narrows
    // what a caller can claim to a file stored after it reserved that no reservation holds: an
    // upload URL never says which file it stored, so nothing here proves the caller stored it.
    if (request.creationTime < held._creationTime) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `File ${request.storageId} was stored before ${request.localStorageId} reserved its upload.`,
      );
    }
    const bound = await this.ctx.db
      .query("uploads")
      .withIndex("by_storageid", (q) => q.eq("storageId", request.storageId))
      .first();
    if (bound !== null) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `File ${request.storageId} is bound to another upload.`,
      );
    }
    await this.ctx.db.patch("uploads", held._id, { storageId: request.storageId });
    return request.storageId;
  }

  /**
   * Of `storageIds`, in order, each file bound to an upload the caller's identity and replica
   * reserved, as it reserved it, else `null`: a replay answers only its own device's files.
   */
  static async carried(
    this: void,
    db: QueryCtx["db"],
    owner: { identity?: string | undefined; replicaId: string },
    storageIds: readonly string[],
  ): Promise<Array<Carried | null>> {
    const out: Array<Carried | null> = [];
    for (const storageId of storageIds) {
      const bound = await db
        .query("uploads")
        .withIndex("by_storageid", (q) => q.eq("storageId", storageId))
        .first();
      out.push(
        bound !== null && bound.identity === owner.identity && bound.replicaId === owner.replicaId
          ? { storageId, sha256: bound.sha256, size: bound.size }
          : null,
      );
    }
    return out;
  }

  /** Forget the upload a deleted file was bound to. */
  async forget(storageId: string): Promise<void> {
    const bound = await this.ctx.db
      .query("uploads")
      .withIndex("by_storageid", (q) => q.eq("storageId", storageId))
      .first();
    if (bound !== null) await this.ctx.db.delete("uploads", bound._id);
  }

  private held(key: Pick<Key, "identity" | "replicaId" | "localStorageId">) {
    return this.ctx.db
      .query("uploads")
      .withIndex("by_identity_and_replicaid_and_localstorageid", (q) =>
        q
          .eq("identity", key.identity)
          .eq("replicaId", key.replicaId)
          .eq("localStorageId", key.localStorageId),
      )
      .unique();
  }
}
