import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import type { GenericId } from "convex/values";

import type { Carried } from "../component/uploads";
import { base64 } from "../lib/base64";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import type { Replayed } from "../../../../docs/spec/files/storage.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/**
 * The files a replicated mutation's run stores ({@link Replayed}). A replay carries,
 * by ordinal, the file its device's run stored there, which the device uploaded before the
 * record: the store at that ordinal answers that file when it holds the same bytes, so the
 * deployment keeps one copy, the device's. A carried file no upload of the replica holds refuses
 * the record, as any record naming a file no upload maps; a store whose bytes differ, or past
 * what the replay carried, is Convex's own: the run wins. Ordinals count across the run and its
 * nested calls, whose arguments carry the counters.
 */
export class Stored {
  #next = 0;

  constructor(
    private readonly ctx: Ctx,
    readonly carried: ReadonlyArray<Carried | null>,
  ) {}

  /** How many files the run and its nested calls stored. */
  get count(): number {
    return this.#next;
  }

  /** Counts on from `count`, the files stored before this run or by its last nested call. */
  hold(count: number): void {
    this.#next = count;
  }

  async store(blob: Blob, options?: { sha256?: string }): Promise<GenericId<"_storage">> {
    const ordinal = this.#next++;
    if (ordinal >= this.carried.length) return await this.ctx.storage.store(blob, options);
    const carried = this.carried[ordinal];
    const id =
      carried === null || carried === undefined
        ? null
        : this.ctx.db.system.normalizeId("_storage", carried.storageId);
    if (carried === null || carried === undefined || id === null) {
      throw hostedError(
        "EMBEDDED_INVALID_ARGUMENT",
        `File ${ordinal} this mutation stored is not one its replica uploaded.`,
      );
    }
    const bytes = new Uint8Array(await blob.arrayBuffer());
    const digest = new Hasher(Domain.FILE).fixed(bytes).finish();
    const same = bytes.byteLength === carried.size && Hex.encode(digest) === carried.sha256;
    // An expected digest the bytes do not have is Convex's own refusal, in its words.
    const expected = options?.sha256 === undefined || options.sha256 === base64(digest);
    if (!same || !expected) return await this.ctx.storage.store(blob, options);
    return id;
  }
}
