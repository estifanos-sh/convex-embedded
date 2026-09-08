/**
 * The actor clock a hosted admission resolves one author-context root against.
 *
 * A production group commits to an engine-derived causal-context root rather than a dependency list
 * (`protocol/crdt/v1/AUTHORING.md`), and a recognized root resolves only to an actor clock and its
 * derived maximum height (`protocol/crdt/v1/DESIGN.md`). This is the hosted half of that
 * resolution: the component folds the groups it holds into a clock, remembers every root that clock
 * passed through, and admits a candidate only when the root it commits to is one of them.
 *
 * The derivation is `src/kernel/clock.ts` — the same module the rest of the kernel uses, and the
 * byte-for-byte counterpart of `crates/convex-crdt/src/checkpoint.rs`. A second spelling of this
 * computation is the one thing that must not exist: the client authors the root and the component
 * checks it, so any divergence here refuses every group a correct client writes.
 *
 * The scope binds the epoch and not the field lineage, matching
 * `crates/convex-crdt/src/engine/context.rs`: the author and the resolver are looking at one
 * field's groups, so what the root has to identify is which applied set the author saw. Lineage
 * binding belongs to the hosted admission guard over published contexts, not here.
 */

import { contextRoot, type ClockEntry } from "../../kernel/clock.js";

/** All zero bytes commit to no context, exactly as `crates/convex-crdt/src/wire.rs` reads one. */
const ZERO_CONTEXT_ROOT = "0".repeat(64);

const ACTOR_BYTES = 16;
const LINEAGE = new Uint8Array(32);

/** One group as the clock reads it: who wrote it, its counter, and the context it claims. */
export type ClockGroup = {
  readonly actorId: string;
  readonly counter: string;
  readonly contextRootHex: string;
};

export type ContextClock = {
  /** Every root this field has passed through, and the greatest height each one proves. */
  readonly known: ReadonlyMap<string, bigint>;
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

/** The published root is `cc1_` plus the digest; the wire carries the digest alone. */
const rootOf = async (epoch: bigint, leaves: ReadonlyMap<string, ClockEntry>): Promise<string> =>
  (await contextRoot(LINEAGE, epoch, [...leaves.values()])).slice(4);

/**
 * Fold this field's groups into their clock, in the order they were delivered.
 *
 * A group's causal height is one past the greatest its own context proves, never a value it
 * supplied: a group that could choose its own height could outrank every group it had actually
 * seen. A group committing to no context proves none and sits at height zero, which is what keeps
 * history written before roots were authored foldable rather than fatal.
 *
 * A group whose own root this clock cannot resolve is left out of it, which is what
 * `crates/convex-crdt/src/engine/fold.rs` does with one: it withholds the group rather than placing
 * it, because a group whose author's view cannot be resolved would be ordered one way here and
 * another way on a replica that could resolve it. Leaving it out is also what keeps the omission
 * safe — a later root claiming a context that includes it cannot resolve either.
 */
export const contextClock = async (
  epoch: bigint,
  groups: readonly ClockGroup[],
): Promise<ContextClock> => {
  const leaves = new Map<string, ClockEntry>();
  const known = new Map<string, bigint>();
  let root = await rootOf(epoch, leaves);
  known.set(root, 0n);
  for (const group of groups) {
    const actor = actorBytes(group.actorId);
    const counter = counterOf(group.counter);
    if (actor === null || counter === null) return { known, root, usable: false };
    const proven =
      group.contextRootHex === ZERO_CONTEXT_ROOT ? -1n : known.get(group.contextRootHex);
    if (proven === undefined) continue;
    const height = proven + 1n;
    const held = leaves.get(group.actorId);
    if (held === undefined || counter >= held.counter) {
      leaves.set(group.actorId, { actor, counter, height });
    }
    root = await rootOf(epoch, leaves);
    let maximum = 0n;
    for (const leaf of leaves.values()) if (leaf.height > maximum) maximum = leaf.height;
    // The earliest set that produced this clock keeps the mapping: a clock summarises an actor by
    // its greatest counter, so a delivery that skipped one can reach a clock it has already been
    // at, and the smaller set is the one every replica agrees on.
    if (!known.has(root)) known.set(root, maximum);
  }
  return { known, root, usable: true };
};
