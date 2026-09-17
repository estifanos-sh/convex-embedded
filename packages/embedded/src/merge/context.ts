/**
 * Context roots bind epoch and actor clock, matching `crates/merge/src/engine/context.rs`.
 * Field lineage is checked by hosted admission, not by this derivation.
 */

import { ClockTrie, type ClockEntry } from "./clock.js";

/** All zero bytes commit to no context, exactly as `crates/merge/src/wire.rs` reads one. */
const ZERO_CONTEXT_ROOT = "0".repeat(64);

const ACTOR_BYTES = 16;
const LINEAGE = new Uint8Array(32);

/** One group as the clock reads it: who wrote it, its counter, and the context it claims. */
export type ClockGroup = {
  readonly id: string;
  readonly actorId: string;
  readonly counter: string;
};

type ClockLeaf = ClockEntry & { readonly groupId: string };
type KnownContext = { readonly height: bigint; readonly dependencies: readonly string[] };

/**
 * A clock at rest, as the deployment keeps it beside a checkpoint so the next import restores it
 * instead of re-deriving every intermediate root. Group ids are the positions of the groups in the
 * checkpoint the snapshot belongs to. Private to whoever stored it: it is not a wire shape and a
 * checkpoint without one still imports by replay.
 */
export type ClockSnapshot = {
  readonly epoch: string;
  readonly usable: boolean;
  readonly root: string;
  readonly leaves: readonly [actorId: string, counter: string, height: string, group: number][];
  readonly known: readonly [root: string, height: string, dependencies: readonly number[]][];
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
const rootOf = (epoch: bigint, trie: ClockTrie): string =>
  trie.contextRoot(LINEAGE, epoch).slice(3);

/**
 * This field's causal clock, advanced in delivery order.
 *
 * A group's causal height is one past the greatest its own context proves, never a value it
 * supplied. A group committing to no context proves none and sits at height zero, preserving
 * history written before roots were authored.
 *
 * A group whose root cannot be resolved is withheld from this clock. A later root claiming a
 * context that includes it therefore cannot resolve either.
 */
export class ContextClock {
  readonly #epoch: bigint;
  #leaves = new Map<string, ClockLeaf>();
  #trie = ClockTrie.EMPTY;
  #known = new Map<string, KnownContext>();
  #root: string;
  #usable = true;

  constructor(epoch: bigint) {
    this.#epoch = epoch;
    this.#root = rootOf(epoch, this.#trie);
    const empty = { height: 0n, dependencies: [] } as const;
    this.#known.set(ZERO_CONTEXT_ROOT, empty);
    this.#known.set(this.#root, empty);
  }

  get root(): string {
    return this.#root;
  }

  get usable(): boolean {
    return this.#usable;
  }

  recognizes(root: string): boolean {
    return this.#known.has(root);
  }

  advance(group: ClockGroup, contextRootHex: string): readonly string[] | undefined {
    if (!this.#usable) return undefined;
    const actor = actorBytes(group.actorId);
    const counter = counterOf(group.counter);
    if (actor === null || counter === null) {
      this.#usable = false;
      return undefined;
    }
    const context =
      contextRootHex === ZERO_CONTEXT_ROOT
        ? { height: -1n, dependencies: [] }
        : this.#known.get(contextRootHex);
    if (context === undefined) return undefined;
    const height = context.height + 1n;
    const held = this.#leaves.get(group.actorId);
    if (held === undefined || counter >= held.counter) {
      const leaf = { actor, counter, height, groupId: group.id };
      this.#leaves.set(group.actorId, leaf);
      this.#trie = this.#trie.with(leaf);
    }
    this.#root = rootOf(this.#epoch, this.#trie);
    if (!this.#known.has(this.#root)) {
      let maximum = 0n;
      for (const leaf of this.#leaves.values()) if (leaf.height > maximum) maximum = leaf.height;
      this.#known.set(this.#root, {
        height: maximum,
        dependencies: [...this.#leaves.values()].map((leaf) => leaf.groupId),
      });
    }
    return context.dependencies;
  }

  copy(): ContextClock {
    const copy = new ContextClock(this.#epoch);
    copy.#leaves = new Map(this.#leaves);
    copy.#trie = this.#trie;
    copy.#known = new Map(this.#known);
    copy.#root = this.#root;
    copy.#usable = this.#usable;
    return copy;
  }

  /** The dependencies a group committing to `contextRootHex` was placed with, if it resolves. */
  dependenciesOf(contextRootHex: string): readonly string[] | undefined {
    if (contextRootHex === ZERO_CONTEXT_ROOT) return [];
    return this.#known.get(contextRootHex)?.dependencies;
  }

  snapshot(groupIndex: ReadonlyMap<string, number>): ClockSnapshot {
    const index = (groupId: string): number => {
      const at = groupIndex.get(groupId);
      if (at === undefined) throw new Error("clock snapshot names a group outside its checkpoint");
      return at;
    };
    return {
      epoch: this.#epoch.toString(),
      usable: this.#usable,
      root: this.#root,
      leaves: [...this.#leaves.entries()].map(([actorId, leaf]) => [
        actorId,
        leaf.counter.toString(),
        leaf.height.toString(),
        index(leaf.groupId),
      ]),
      known: [...this.#known.entries()].map(([root, context]) => [
        root,
        context.height.toString(),
        context.dependencies.map(index),
      ]),
    };
  }

  static restore(snapshot: ClockSnapshot, groupIds: readonly string[]): ContextClock {
    const clock = new ContextClock(BigInt(snapshot.epoch));
    const groupId = (at: number): string => {
      const id = groupIds[at];
      if (id === undefined) throw new Error("clock snapshot names a group outside its checkpoint");
      return id;
    };
    for (const [actorId, counter, height, group] of snapshot.leaves) {
      const actor = actorBytes(actorId);
      if (actor === null) throw new Error("clock snapshot names an invalid actor");
      const leaf = {
        actor,
        counter: BigInt(counter),
        height: BigInt(height),
        groupId: groupId(group),
      };
      clock.#leaves.set(actorId, leaf);
      clock.#trie = clock.#trie.with(leaf);
    }
    clock.#known = new Map(
      snapshot.known.map(([root, height, dependencies]) => [
        root,
        { height: BigInt(height), dependencies: dependencies.map(groupId) },
      ]),
    );
    clock.#root = snapshot.root;
    clock.#usable = snapshot.usable;
    return clock;
  }
}
