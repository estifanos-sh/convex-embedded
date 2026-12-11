import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import type { Key } from "../../../../docs/spec/storage/cipher.md";
import type { Slotted } from "../../../../docs/spec/runtime/port.yaml";
import type { Slot as Rule } from "../../../../docs/spec/sync/keys.yaml";

/** {@link Slotted} {@link Rule} */
export interface Slot {
  /** {@link Slotted} */
  read(name: string): Promise<Uint8Array | undefined>;
  /** {@link Slotted} */
  fill(name: string, secret: Uint8Array): Promise<void>;
  /** {@link Slotted} */
  empty(name: string): Promise<void>;
}

/** {@link Slotted} {@link Key} */
export function storeSlot(path: string): string {
  return Hex.encode(
    new Hasher(Domain.SEAL_SLOT)
      .text("store")
      .text(path.split("/").pop() ?? path)
      .finish(),
  );
}
