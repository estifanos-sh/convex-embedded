/**
 * A list chunk's item as the chunk spells it (`codec.ts`): its id, its value framed by its length,
 * and its declared keys' entries where it holds any, `slot zig(counter) uv(2 len + keyed) value
 * slots?`. The value is decoded when a fold or a render first reads it, and written again as its
 * bytes while it stands, so a fold placing a key beside a large item neither decodes nor encodes
 * the item's value. `crates/sequence/src/chunk/items.rs` spells it alike.
 */
import type { Value } from "convex/values";

import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { type Item, ItemId } from "./items";
import { indexed } from "./names";
import { Slots } from "./slots";

export class Parcel implements Item {
  #value: Value = null;
  /** The value's encoding while the value stands as it. */
  #bytes: Uint8Array | undefined;
  /** Whether {@link value} holds the value, decoded or set. */
  #read: boolean;

  constructor(
    readonly id: ItemId,
    held: { readonly value: Value } | { readonly bytes: Uint8Array },
    public keyed?: Slots,
  ) {
    if ("bytes" in held) {
      this.#bytes = held.bytes;
      this.#read = false;
    } else {
      this.#value = held.value;
      this.#read = true;
    }
  }

  get value(): Value {
    if (!this.#read) {
      const reader = new Reader(this.#bytes ?? new Uint8Array());
      this.#value = reader.value();
      reader.finish();
      this.#read = true;
    }
    return this.#value;
  }

  set value(next: Value) {
    this.#value = next;
    this.#read = true;
    this.#bytes = undefined;
  }

  /** The item under `id`, its value as it stands, its entries copied. */
  named(id: ItemId): Parcel {
    const out = new Parcel(id, { value: this.#value }, this.keyed?.clone());
    out.#bytes = this.#bytes;
    out.#read = this.#read;
    return out;
  }

  write(out: Bytes): void {
    this.id.write(out, indexed());
    if (this.#bytes === undefined) {
      const value = new Bytes();
      value.value(this.#value);
      this.#bytes = value.finish();
    }
    out.count(this.#bytes.length * 2 + (this.keyed === undefined ? 0 : 1));
    out.raw(this.#bytes);
    this.keyed?.write(out);
  }

  static read(this: void, reader: Reader): Parcel {
    const id = ItemId.read(reader, indexed());
    const framed = reader.u32();
    const bytes = reader.take(Math.floor(framed / 2));
    return new Parcel(id, { bytes }, framed % 2 === 1 ? Slots.read(reader, 0) : undefined);
  }
}
