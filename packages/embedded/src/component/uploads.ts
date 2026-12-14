import { v, type Infer } from "convex/values";

import { hostedError } from "../lib/error";
import { type Carried } from "./carried";
import type { MutationCtx, QueryCtx } from "./server";
import type {
  Bind,
  Elsewhere,
  One,
  Provenance,
  Reserve,
} from "../../../../docs/spec/files/upload.yaml";
import type { Replayed } from "../../../../docs/spec/files/storage.yaml";
import type { Stated } from "../../../../docs/spec/fields/sealed.yaml";

/** {@link Reserve} */
const uploadKey = {
  identity: v.string().optional(),
  replicaId: v.string(),
  localStorageId: v.string(),
};

export const reserveRequestValidator = () =>
  v.object({
    ...uploadKey,
    sha256: v.string(),
    size: v.number(),
    sealed: v.boolean(),
  });

export const bindRequestValidator = () =>
  v.object({
    ...uploadKey,
    storageId: v.string(),
    sha256: v.string(),
    size: v.number(),
    creationTime: v.number(),
  });

type Key = Infer<ReturnType<typeof reserveRequestValidator>>;

/** {@link Provenance}, {@link Elsewhere} */
export class Uploads {
  constructor(private readonly ctx: MutationCtx) {}

  /** {@link One} */
  async reserve(
    request: Infer<ReturnType<typeof reserveRequestValidator>>,
  ): Promise<string | null> {
    const held = await this.held(request);
    if (held !== null) {
      if (
        held.sha256 !== request.sha256 ||
        held.size !== request.size ||
        held.sealed !== request.sealed
      ) {
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `Upload ${request.localStorageId} was reserved with another sha256, size or seal.`,
        );
      }
      return held.status.kind === "bound" ? held.status.storageId : null;
    }
    const open = await this.ctx.db
      .query("uploads")
      .withIndex("by_identity_and_replicaid_and_status", (q) =>
        q
          .eq("identity", request.identity)
          .eq("replicaId", request.replicaId)
          .eq("status.kind", "reserved"),
      )
      .first();
    if (open !== null) await this.ctx.db.delete("uploads", open._id);
    const { identity, ...upload } = request;
    await this.ctx.db.insert("uploads", {
      ...(identity === undefined ? {} : { identity }),
      ...upload,
      status: { kind: "reserved" },
    });
    return null;
  }

  /** {@link Bind} */
  async bind(request: Infer<ReturnType<typeof bindRequestValidator>>): Promise<string> {
    const held = await this.held(request);
    if (held === null) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `Upload ${request.localStorageId} holds no reservation.`,
      );
    }
    if (held.status.kind === "bound") return held.status.storageId;
    if (held.sha256 !== request.sha256 || held.size !== request.size) {
      throw hostedError(
        "EMBEDDED_REJECTED",
        `The file uploaded for ${request.localStorageId} does not match the sha256 and size it reserved.`,
      );
    }
    // {@link Bind}
    if (request.creationTime < held._creationTime) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `File ${request.storageId} was stored before ${request.localStorageId} reserved its upload.`,
      );
    }
    const bound = await this.ctx.db
      .query("uploads")
      .withIndex("by_storageid", (q) => q.eq("status.storageId", request.storageId))
      .first();
    if (bound !== null) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `File ${request.storageId} is bound to another upload.`,
      );
    }
    await this.ctx.db.patch("uploads", held._id, {
      status: { kind: "bound", storageId: request.storageId },
    });
    return request.storageId;
  }

  /** {@link Replayed} */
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
        .withIndex("by_storageid", (q) => q.eq("status.storageId", storageId))
        .first();
      out.push(
        bound !== null && bound.identity === owner.identity && bound.replicaId === owner.replicaId
          ? { storageId, sha256: bound.sha256, size: bound.size }
          : null,
      );
    }
    return out;
  }

  /** {@link Stated} */
  static async sealed(
    this: void,
    db: QueryCtx["db"],
    storageIds: readonly string[],
  ): Promise<string[]> {
    const out: string[] = [];
    for (const storageId of storageIds) {
      const bound = await db
        .query("uploads")
        .withIndex("by_storageid", (q) => q.eq("status.storageId", storageId))
        .first();
      if (bound?.sealed === true) out.push(storageId);
    }
    return out;
  }

  /** {@link Provenance} */
  async forget(storageId: string): Promise<void> {
    const bound = await this.ctx.db
      .query("uploads")
      .withIndex("by_storageid", (q) => q.eq("status.storageId", storageId))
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
