import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import type { GenericId } from "convex/values";

import type { Carried } from "../component/carried";
import type { Filed } from "./batch";
import { Frames } from "./frames";
import { base64 } from "../lib/base64";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import type { Replayed } from "../../../../docs/spec/files/storage.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/** {@link Replayed} */
export class Stored {
  #next = 0;
  readonly #carried: ReadonlyMap<number, Carried | null>;
  readonly #frames: Frames<Filed>;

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

  async store(blob: Blob, options?: { sha256?: string }): Promise<GenericId<"_storage">> {
    const ordinal = this.#next++;
    const carried = this.#carried.get(ordinal);
    if (carried === undefined) return await this.ctx.storage.store(blob, options);
    const id =
      carried === null ? null : this.ctx.db.system.normalizeId("_storage", carried.storageId);
    if (carried === null || id === null) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `File ${ordinal} this mutation stored is not one its replica uploaded.`,
      );
    }
    const bytes = new Uint8Array(await blob.arrayBuffer());
    const digest = new Hasher(Domain.FILE).fixed(bytes).finish();
    const same = bytes.byteLength === carried.size && Hex.encode(digest) === carried.sha256;
    const expected = options?.sha256 === undefined || options.sha256 === base64(digest);
    if (!same || !expected) return await this.ctx.storage.store(blob, options);
    return id;
  }
}
