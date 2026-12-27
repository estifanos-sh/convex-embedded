import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import { type GenericId, type Infer, v } from "convex/values";

import { carriedValidator } from "../component/carried";
import { frameValidator } from "../component/viewed";
import { Frames } from "./frames";
import { base64 } from "../lib/base64";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import type { Replayed } from "../../../../docs/spec/files/storage.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** docs/spec/files/storage.yaml, Replayed */
export const claimValidator = () =>
  v.object({ ordinal: v.number(), storageId: v.string(), sha256: v.string(), size: v.number() });
export type Claim = Infer<ReturnType<typeof claimValidator>>;

/** {@link Replayed} */
export const filedValidator = () =>
  v.object({
    ordinal: v.number(),
    frame: frameValidator(),
    file: v.union(carriedValidator(), v.null(), v.object({ claimed: v.string() })),
  });
export type Filed = Infer<ReturnType<typeof filedValidator>>;

/** {@link Replayed} */
export class Stored {
  #next = 0;
  readonly #carried: ReadonlyMap<number, Filed["file"]>;
  readonly #frames: Frames<Filed>;
  /** docs/spec/files/storage.yaml, Replayed */
  readonly claims: Claim[] = [];

  constructor(
    private readonly ctx: Ctx,
    files: readonly Filed[],
  ) {
    this.#carried = new Map(files.map(({ ordinal, file }) => [ordinal, file]));
    this.#frames = new Frames(files);
  }

  within(key: string): Filed[] {
    return this.#frames.within(key);
  }

  get count(): number {
    return this.#next;
  }

  hold(count: number): void {
    this.#next = count;
  }

  absorb(claims: readonly Claim[]): void {
    this.claims.push(...claims);
  }

  async store(blob: Blob, options?: { sha256?: string }): Promise<GenericId<"_storage">> {
    const ordinal = this.#next++;
    const carried = this.#carried.get(ordinal);
    if (carried === undefined) return await this.ctx.storage.store(blob, options);
    const storageId =
      carried === null ? null : "claimed" in carried ? carried.claimed : carried.storageId;
    const id = storageId === null ? null : this.ctx.db.system.normalizeId("_storage", storageId);
    if (carried === null || storageId === null || id === null) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `File ${ordinal} this mutation stored is not one its replica uploaded.`,
      );
    }
    const bytes = new Uint8Array(await blob.arrayBuffer());
    const digest = new Hasher(Domain.FILE).fixed(bytes).finish();
    const expected = options?.sha256 === undefined || options.sha256 === base64(digest);
    if (!expected) return await this.ctx.storage.store(blob, options);
    if ("claimed" in carried) {
      this.claims.push({ ordinal, storageId, sha256: Hex.encode(digest), size: bytes.byteLength });
      return id;
    }
    const same = bytes.byteLength === carried.size && Hex.encode(digest) === carried.sha256;
    if (!same) return await this.ctx.storage.store(blob, options);
    return id;
  }
}
