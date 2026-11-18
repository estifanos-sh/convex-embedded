import type { Slot as Rule } from "../../../../docs/spec/sync/keys.yaml";

/**
 * The host's secret slot, one a principal, which holds the device's 32-byte Ed25519 seed for the
 * partition the core names it by ({@link Rule}): the core reads it once a partition it stands in,
 * and fills a slot that held none, once. A slot is never overwritten: a fill of one that holds a
 * seed is refused.
 */
export interface Slot {
  /** What the slot `name` holds, none when it is empty. */
  read(name: string): Promise<Uint8Array | undefined>;
  /** Writes `secret` to the empty slot `name`, durably, before it resolves. */
  fill(name: string, secret: Uint8Array): Promise<void>;
}
