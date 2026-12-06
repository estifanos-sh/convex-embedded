import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import type { Slot as Rule } from "../../../../docs/spec/sync/keys.yaml";
import type { Key } from "../../../../docs/spec/storage/cipher.md";

/**
 * The host's secret slot, one a principal, which holds the device's 32-byte Ed25519 seed for the
 * partition the core names it by ({@link Rule}): the core reads it once a partition it stands in,
 * and fills a slot that held none, once. A slot is never overwritten: a fill of one that holds a
 * seed is refused. Every slot is kept on this device: no host here has an end-to-end encrypted
 * credential sync, so a `recovery` slot the core names `synced` is kept as the others are.
 */
export interface Slot {
  /** What the slot `name` holds, none when it is empty. */
  read(name: string): Promise<Uint8Array | undefined>;
  /** Writes `secret` to the empty slot `name`, durably, before it resolves. */
  fill(name: string, secret: Uint8Array): Promise<void>;
  /** Removes the slot `name`, durably, before it resolves; an absent slot is empty already. */
  empty(name: string): Promise<void>;
}

/**
 * The name of the slot the store at `path` keeps its key in, as the core names it: a digest of its
 * kind and the store's file name, so no device's slot shares it ({@link Key}).
 */
export function storeSlot(path: string): string {
  return Hex.encode(
    new Hasher(Domain.SEAL_SLOT)
      .text("store")
      .text(path.split("/").pop() ?? path)
      .finish(),
  );
}
