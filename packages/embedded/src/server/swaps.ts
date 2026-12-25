import { ConvexError } from "convex/values";

import { Hasher } from "../lib/digest";
import { Domain } from "../lib/domain";
import type { SealedImage } from "./batch";
import type { Recorder } from "./recorder";
import type { Opens } from "./opens";
import type { Audience, Image, Opened } from "../../../../docs/spec/fields/sealed.yaml";
import type { Superseded } from "../../../../docs/spec/mutations/admission.yaml";
import type { Departed } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Image}, {@link Superseded}, {@link Departed}, {@link Audience}, {@link Opened} */
export class Swaps {
  constructor(private readonly capture: Recorder) {}

  async apply(images: readonly SealedImage[], opens: Opens): Promise<void> {
    await this.#swap(images, opens);
    await this.#filled(opens);
  }

  async #swap(images: readonly SealedImage[], opens: Opens): Promise<void> {
    if (images.length === 0) return;
    const hasher = new Hasher(Domain.VALUE);
    for (const { table, rowId, field, reads, envelope } of await this.capture.lineages.bindFields(
      images,
    )) {
      const id = this.capture.normalized(table, rowId);
      const row =
        id === null || !this.capture.seals(table, id, field)
          ? undefined
          : await this.capture.row(table, id);
      if (id === null || !row || (await this.capture.keylessly(table, field, row)))
        throw new ConvexError({
          code: "EMBEDDED_REJECTED",
          reason: "superseded",
          message: "A sealed value names a field its run did not seal.",
        });
      const held = row[field];
      const computed = opens.reads(held);
      const met =
        computed ??
        (held instanceof ArrayBuffer && (opens.argued(held) || this.capture.moved(table, id, field))
          ? [hasher.reset(Domain.VALUE).fixed(new Uint8Array(held)).finish()]
          : undefined);
      if (met === undefined || !Swaps.#same(met, reads))
        throw new ConvexError({
          code: "EMBEDDED_REJECTED",
          reason: computed === undefined ? "moved" : "superseded",
          message:
            computed === undefined
              ? "A moved row's sealed field holds an envelope other than the one its mover sealed again."
              : "A sealed value was computed over envelopes other than the ones its row holds.",
        });
      await this.capture.patch(table, id, { [field]: envelope });
    }
  }

  /** {@link Opened} */
  async #filled(opens: Opens): Promise<void> {
    if (opens.count === 0) return;
    for (const [table, rowId, { cells }] of this.capture.cells.entries()) {
      const id = this.capture.normalized(table, rowId);
      const row = id === null ? null : await this.capture.row(table, id);
      for (const field of cells) opens.filled(row?.[field]);
    }
  }

  static #same(this: void, met: readonly Uint8Array[], named: readonly ArrayBuffer[]): boolean {
    return (
      met.length === named.length &&
      met.every((digest, at) => {
        const bytes = new Uint8Array(named[at] ?? new ArrayBuffer(0));
        return bytes.length === digest.length && bytes.every((byte, i) => byte === digest[i]);
      })
    );
  }
}
