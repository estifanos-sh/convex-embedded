import { ConvexError } from "convex/values";

import { Domain } from "../lib/domain";
import { Hasher } from "../lib/digest";
import type { WriteRecord } from "../lib/write";
import type { Opens } from "./opens";
import type { Writer } from "./writer";
import type { Audience, Image, Opened } from "../../../../docs/spec/fields/sealed.yaml";
import type { Superseded } from "../../../../docs/spec/mutations/admission.yaml";
import type { Departed } from "../../../../docs/spec/sync/peers.yaml";

type Images = NonNullable<WriteRecord["sealed"]>;

/** {@link Image}, {@link Superseded}, {@link Departed}, {@link Audience}, {@link Opened} */
export class Swaps {
  constructor(private readonly writer: Writer) {}

  async apply(images: Images, opens: Opens): Promise<void> {
    await this.#swap(images, opens);
    await this.#filled(opens);
  }

  async #swap(images: Images, opens: Opens): Promise<void> {
    if (images.length === 0) return;
    const hasher = new Hasher(Domain.VALUE);
    for (const { table, rowId, field, reads, envelope } of await this.writer.ids.bindFields(
      images,
    )) {
      const id = this.writer.normalizeId(table, rowId);
      const row =
        id === null || !this.writer.sealed(table, id, field)
          ? null
          : await this.writer.stored(table, id);
      const sealed = this.writer.installation.sealed.get(table)?.get(field);
      if (id === null || row === null || sealed === undefined || (await this.#keyless(sealed, row)))
        throw new ConvexError({
          code: "EMBEDDED_REJECTED",
          reason: "superseded",
          message: "A sealed value names a field its run did not seal.",
        });
      const held = row[field];
      const computed = opens.reads(held);
      const met =
        computed ??
        (held instanceof ArrayBuffer &&
        (opens.argued(held) || (await this.writer.moved(table, id, field)))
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
      await this.writer.patch(table, id, { [field]: envelope });
    }
  }

  /** {@link Image} */
  async #keyless(
    { table, audience }: { readonly table: string; readonly audience: string },
    row: Record<string, unknown>,
  ): Promise<boolean> {
    const named = row[audience];
    const id = typeof named === "string" ? this.writer.normalizeId(table, named) : null;
    return id !== null && (await this.writer.audiences.keyless(table, id));
  }

  /** {@link Opened} */
  async #filled(opens: Opens): Promise<void> {
    if (opens.count === 0) return;
    for (const [table, rowId, field] of this.writer.written.entries()) {
      const row = await this.writer.stored(table, rowId);
      opens.filled(row?.[field]);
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
