import { v, type Infer } from "convex/values";

import { hostedError } from "../lib/error";
import { Rows as Keyed } from "../lib/rows";
import { type Carried } from "./carried";
import { Filings, type Vault } from "./filings";
import { Keyrings } from "./keyring";
import type { Seal } from "./seal";
import type { Doc, MutationCtx, QueryCtx } from "./server";
import type {
  Bind,
  Elsewhere,
  One,
  Provenance,
  Reserve,
} from "../../../../docs/spec/files/upload.yaml";
import type { Replayed } from "../../../../docs/spec/files/storage.yaml";
import type { Attached, Named } from "../../../../docs/spec/fields/sealed.yaml";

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
    sealed: v.union(v.literal(false), v.string()),
  });

export const bindRequestValidator = () =>
  v.object({
    ...uploadKey,
    storageId: v.string(),
    sha256: v.string(),
    size: v.number(),
    creationTime: v.number(),
    user: v.optional(v.string()),
  });

type Bound = Extract<Doc<"uploads">["status"], { kind: "bound" }>;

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
    const bound = await Uploads.#stored(this.ctx.db, request.storageId);
    if (bound !== null) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `File ${request.storageId} is bound to another upload.`,
      );
    }
    await this.ctx.db.patch("uploads", held._id, {
      status: {
        kind: "bound",
        storageId: request.storageId,
        claim: await this.#claim(held.sealed, request.user),
      },
    });
    return request.storageId;
  }

  /** {@link Named} */
  async #claim(handle: string | false, user: string | undefined): Promise<Bound["claim"]> {
    if (handle === false || user === undefined) return { kind: "none" };
    const [filing, other] = await new Filings(this.ctx.db).first(user, handle, 2);
    if (filing === undefined) return { kind: "open", user };
    const { table, row } = filing;
    const seat =
      other === undefined ? await new Keyrings(this.ctx).seated(user, table, row) : undefined;
    return seat === undefined ? { kind: "none" } : { kind: "vault", table, row };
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
      const bound = await Uploads.#stored(db, storageId);
      out.push(
        bound !== null && bound.identity === owner.identity && bound.replicaId === owner.replicaId
          ? { storageId, sha256: bound.sha256, size: bound.size }
          : null,
      );
    }
    return out;
  }

  /** {@link Named} */
  static async seals(
    this: void,
    ctx: QueryCtx,
    caller: string | undefined,
    storageIds: readonly string[],
  ): Promise<Seal[]> {
    const read = new Keyed<boolean>();
    const reads = async ({ table, row }: Vault) => {
      if (caller === undefined) return false;
      const held = read.get(table, row);
      if (held !== undefined) return held;
      const seated = (await new Keyrings(ctx).seated(caller, table, row)) === "member";
      read.set(table, row, seated);
      return seated;
    };
    const out: Seal[] = [];
    for (const storageId of storageIds) {
      const bound = await Uploads.#stored(ctx.db, storageId);
      if (bound === null || bound.sealed === false) {
        out.push("plain");
        continue;
      }
      const vault = await Uploads.#vault(ctx.db, bound.sealed, bound.status);
      out.push(vault !== undefined && (await reads(vault)) ? vault : "sealed");
    }
    return out;
  }

  /** {@link Attached} */
  static async judge(
    this: void,
    db: QueryCtx["db"],
    files: readonly (Vault & { readonly storageId: string; readonly place: string })[],
  ): Promise<void> {
    for (const { storageId, table, row, place } of files) {
      const bound = await Uploads.#stored(db, storageId);
      const vault =
        bound === null || bound.sealed === false
          ? undefined
          : await Uploads.#vault(db, bound.sealed, bound.status);
      if (vault !== undefined && (vault.table !== table || vault.row !== row))
        throw hostedError(
          "EMBEDDED_INVALID_ARGUMENT",
          `${place} names a file sealed to another audience than the row's: name one sealed to it.`,
        );
    }
  }

  /** {@link Provenance} */
  static async #stored(
    this: void,
    db: QueryCtx["db"],
    storageId: string,
  ): Promise<Doc<"uploads"> | null> {
    return await db
      .query("uploads")
      .withIndex("by_storageid", (q) => q.eq("status.storageId", storageId))
      .first();
  }

  /** {@link Named} */
  static async #vault(
    this: void,
    db: QueryCtx["db"],
    handle: string,
    status: Doc<"uploads">["status"],
  ): Promise<Vault | undefined> {
    if (status.kind === "reserved" || status.claim.kind === "none") return undefined;
    if (status.claim.kind === "vault") {
      const { table, row } = status.claim;
      return { table, row };
    }
    const [filing] = await new Filings(db).first(status.claim.user, handle, 1);
    return filing?.seated === true ? { table: filing.table, row: filing.row } : undefined;
  }

  /** {@link Provenance} */
  async forget(storageId: string): Promise<void> {
    const bound = await Uploads.#stored(this.ctx.db, storageId);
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
