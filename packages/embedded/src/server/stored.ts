import type { GenericDataModel, GenericMutationCtx } from "convex/server";
import type { GenericId } from "convex/values";

import type { Carried } from "../component/uploads";
import type { Filed } from "./batch";
import { Frames } from "./frames";
import { base64 } from "../lib/base64";
import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { hostedError } from "../lib/error";
import type { Replayed } from "../../../../docs/spec/files/storage.yaml";

type Ctx = GenericMutationCtx<GenericDataModel>;

/**
 * The files a replicated mutation's run stores ({@link Replayed}). A replay carries,
 * by ordinal, the file its device's run stored and kept there, which the device uploaded before
 * the record: the store at that ordinal answers that file when it holds the same bytes, so the
 * deployment keeps one copy, the device's. A carried file no upload of the replica holds refuses
 * the record, as any record naming a file no upload maps; a store whose bytes differ, or at an
 * ordinal the replay carries none at, is Convex's own: the run wins. Ordinals count across the run
 * and its nested calls, whose arguments carry the counters and the files each call's own made.
 */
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

  /** The files the run's call `key` and its own calls stored. */
  within(key: string): Filed[] {
    return this.#frames.within(key);
  }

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
    // An expected digest the bytes do not have is Convex's own refusal, in its words.
    const expected = options?.sha256 === undefined || options.sha256 === base64(digest);
    if (!same || !expected) return await this.ctx.storage.store(blob, options);
    return id;
  }
}
