import { ConvexError } from "convex/values";

import { Hasher } from "../lib/digest";
import { Domain } from "../lib/domain";
import type { Swap } from "./batch";
import type { Capture } from "./capture";
import type { Audience } from "../../../../docs/spec/fields/sealed.yaml";
import type { Departed } from "../../../../docs/spec/sync/peers.yaml";

/**
 * {@link Departed}, {@link Audience}: the envelopes a record's device sealed again to a moved row's
 * new audience, swapped in after the handler's replay. A swap whose row holds another envelope than
 * the one its digest names, an edit sealed to the old audience committed after the mover read the row, refuses the
 * record `EMBEDDED_REJECTED` `moved`, its run rolled back whole, so no swap reverts that edit.
 */
export class Swaps {
  constructor(private readonly capture: Capture) {}

  async apply(swaps: readonly Swap[]): Promise<void> {
    if (swaps.length === 0) return;
    const hasher = new Hasher(Domain.VALUE);
    for (const { table, rowId, field, digest, envelope } of await this.capture.lineages.bindFields(
      swaps,
    )) {
      const id = this.capture.normalizeId(table, rowId);
      const held = id === null ? undefined : (await this.capture.row(table, id))?.[field];
      if (
        id === null ||
        !(held instanceof ArrayBuffer) ||
        !Swaps.#same(hasher.reset(Domain.VALUE).fixed(new Uint8Array(held)).finish(), digest)
      )
        throw new ConvexError({
          code: "EMBEDDED_REJECTED",
          reason: "moved",
          message:
            "A moved row's sealed field holds an envelope other than the one its mover sealed again.",
        });
      await this.capture.patch(table, id, { [field]: envelope });
    }
  }

  static #same(this: void, digest: Uint8Array, named: ArrayBuffer): boolean {
    const bytes = new Uint8Array(named);
    return bytes.length === digest.length && bytes.every((byte, at) => byte === digest[at]);
  }
}
