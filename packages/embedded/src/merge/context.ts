/**
 * Context roots bind epoch and actor clock, matching `crates/merge/src/engine/context.rs`.
 * Field lineage is checked by hosted admission, not by this derivation.
 */

import { contextRoot, type ClockEntry } from "./clock.js";

/** All zero bytes commit to no context, exactly as `crates/merge/src/wire.rs` reads one. */
const ZERO_CONTEXT_ROOT = "0".repeat(64);

const ACTOR_BYTES = 16;
const LINEAGE = new Uint8Array(32);

/** One group as the clock reads it: who wrote it, its counter, and the context it claims. */
export type ClockGroup = {
  readonly id: string;
  readonly actorId: string;
  readonly counter: string;
  readonly contextRootHex: string;
};

export type ContextClock = {
  /** Every root this field has passed through, and the greatest height each one proves. */
  readonly known: ReadonlyMap<string, bigint>;
  /** The causal frontier named by each root this field has passed through. */
  readonly dependencies: ReadonlyMap<string, readonly string[]>;
  /** The root a group authored against this field's current state commits to. */
  readonly root: string;
  /**
   * Cleared by a group whose identity the clock cannot read, because a clock derived without it
   * would name an applied set this field does not have. Nothing is recognized rather than
   * something wrong being recognized.
   */
  readonly usable: boolean;
};

const actorBytes = (actor: string): Uint8Array | null => {
  if (actor.length !== ACTOR_BYTES * 2 || !/^[0-9a-f]+$/.test(actor)) return null;
  const out = new Uint8Array(ACTOR_BYTES);
  for (let index = 0; index < ACTOR_BYTES; index += 1) {
    out[index] = Number.parseInt(actor.slice(index * 2, index * 2 + 2), 16);
  }
  return out;
};

const counterOf = (counter: string): bigint | null => {
  if (!/^[0-9]+$/.test(counter)) return null;
  return BigInt(counter);
};

/** The published root is `cc_` plus the digest; the wire carries the digest alone. */
const rootOf = (epoch: bigint, leaves: ReadonlyMap<string, ClockEntry>): string =>
  contextRoot(LINEAGE, epoch, [...leaves.values()]).slice(3);

/**
 * Fold this field's groups into their clock, in the order they were delivered.
 *
 * A group's causal height is one past the greatest its own context proves, never a value it
 * supplied: a group that could choose its own height could outrank every group it had actually
 * seen. A group committing to no context proves none and sits at height zero, which is what keeps
 * history written before roots were authored foldable rather than fatal.
 *
 * A group whose own root this clock cannot resolve is left out of it, which is what
 * `crates/merge/src/engine/fold.rs` does with one: it withholds the group rather than placing
 * it, because a group whose author's view cannot be resolved would be ordered one way here and
 * another way on a replica that could resolve it. Leaving it out is also what keeps the omission
 * safe — a later root claiming a context that includes it cannot resolve either.
 */
export const contextClock = (epoch: bigint, groups: readonly ClockGroup[]): ContextClock => {
  const leaves = new Map<string, ClockEntry & { groupId: string }>();
  const known = new Map<string, bigint>();
  const dependencies = new Map<string, readonly string[]>([[ZERO_CONTEXT_ROOT, []]]);
  let root = rootOf(epoch, leaves);
  known.set(root, 0n);
  dependencies.set(root, []);
  for (const group of groups) {
    const actor = actorBytes(group.actorId);
    const counter = counterOf(group.counter);
    if (actor === null || counter === null) return { known, dependencies, root, usable: false };
    const proven =
      group.contextRootHex === ZERO_CONTEXT_ROOT ? -1n : known.get(group.contextRootHex);
    if (proven === undefined) continue;
    const height = proven + 1n;
    const held = leaves.get(group.actorId);
    if (held === undefined || counter >= held.counter) {
      leaves.set(group.actorId, { actor, counter, height, groupId: group.id });
    }
    root = rootOf(epoch, leaves);
    let maximum = 0n;
    for (const leaf of leaves.values()) if (leaf.height > maximum) maximum = leaf.height;
    // The earliest set that produced this clock keeps the mapping: a clock summarises an actor by
    // its greatest counter, so a delivery that skipped one can reach a clock it has already been
    // at, and the smaller set is the one every replica agrees on.
    if (!known.has(root)) {
      known.set(root, maximum);
      dependencies.set(
        root,
        [...leaves.values()].map((leaf) => leaf.groupId),
      );
    }
  }
  return { known, dependencies, root, usable: true };
};
