import { Context, LINEAGE, type ContextLeaf, type ResolvedContext } from "./context.js";
import { unhex } from "./identity.js";
import type { ClockSnapshot } from "./snapshot.js";
import { ClockTrie } from "./trie.js";

const ACTOR_BYTES = 16;

/** One group as the clock reads it: who wrote it, its counter, and the context it claims. */
export type ClockGroup = {
  readonly id: string;
  readonly actorId: string;
  readonly counter: string;
};

const actorBytes = (actor: string): Uint8Array | null => {
  if (actor.length !== ACTOR_BYTES * 2 || !/^[0-9a-f]+$/.test(actor)) return null;
  return unhex(actor);
};

const digits = (counter: string): bigint | null => {
  if (!/^[0-9]+$/.test(counter)) return null;
  return BigInt(counter);
};

/**
 * This field's causal clock, advanced in delivery order.
 *
 * A group's causal height is one past the greatest its own context proves, never a value it
 * supplied; a first group stands on the empty clock and sits at height one.
 *
 * A context is resolved from the leaves the group carries, not from whether this clock passed
 * through the same root in its own delivery order — two replicas applying concurrent groups never
 * do. Each leaf must name a group this clock has applied at the height the leaf claims, and the
 * leaves must digest to the root; the digest is cached by root so a run of groups standing on the
 * same context hashes it once.
 */
export class Clock {
  readonly #epoch: bigint;
  #leaves = new Map<string, ContextLeaf>();
  #heights = new Map<string, bigint>();
  #trie = ClockTrie.EMPTY;
  #resolved = new Map<string, ResolvedContext>();
  #root: string;
  #usable = true;

  constructor(epoch: bigint) {
    this.#epoch = epoch;
    this.#root = this.#trie.root(LINEAGE, epoch).slice(3);
    this.#resolved.set(this.#root, { height: 1n, dependencies: [] });
  }

  /** The clock a checkpoint was folded with, restored beside its frames instead of replayed. */
  static restore(snapshot: ClockSnapshot, groupIds: readonly string[]): Clock {
    if (snapshot.heights.length !== groupIds.length) {
      throw new Error("clock snapshot does not cover its checkpoint");
    }
    const clock = new Clock(BigInt(snapshot.epoch));
    for (const [actorId, counter, height] of snapshot.leaves) {
      const actor = actorBytes(actorId);
      if (actor === null) throw new Error("clock snapshot names an invalid actor");
      const leaf = { actor, counter: BigInt(counter), height: BigInt(height) };
      clock.#leaves.set(actorId, leaf);
      clock.#trie = clock.#trie.with(leaf);
    }
    for (const [index, id] of groupIds.entries()) {
      const height = snapshot.heights[index];
      if (height !== null && height !== undefined) clock.#heights.set(id, BigInt(height));
    }
    clock.#root = snapshot.root;
    clock.#usable = snapshot.usable;
    return clock;
  }

  get root(): string {
    return this.#root;
  }

  get usable(): boolean {
    return this.#usable;
  }

  /** The context this clock stands on, for the next group authored here. */
  get context(): Context {
    return new Context(
      [...this.#leaves.entries()]
        .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
        .map(([, leaf]) => leaf),
    );
  }

  /** Resolve the context a group claims: its leaves, all applied at the heights they name. */
  resolve(rootHex: string, claimed: Context): ResolvedContext | undefined {
    if (!this.#usable) return undefined;
    const cached = this.#resolved.get(rootHex);
    if (cached !== undefined) return cached;
    const context = claimed.resolve(this.#epoch, rootHex, (id) => this.#heights.get(id));
    if (context !== undefined) this.#resolved.set(rootHex, context);
    return context;
  }

  /**
   * Whether a claimed context names work this clock has not applied. Such a context is not wrong,
   * only early: the group it names may still arrive, so the claim is deferred rather than refused.
   */
  missing(claimed: Context): boolean {
    return claimed.groupIds.some((id) => !this.#heights.has(id));
  }

  /** Place one group that resolved to `context`; the clock then stands on it too. */
  apply(group: ClockGroup, context: ResolvedContext): void {
    if (!this.#usable) return;
    const actor = actorBytes(group.actorId);
    const counter = digits(group.counter);
    if (actor === null || counter === null) {
      this.#usable = false;
      return;
    }
    this.#heights.set(group.id, context.height);
    const held = this.#leaves.get(group.actorId);
    if (held === undefined || counter >= held.counter) {
      const leaf = { actor, counter, height: context.height };
      this.#leaves.set(group.actorId, leaf);
      this.#trie = this.#trie.with(leaf);
    }
    this.#root = this.#trie.root(LINEAGE, this.#epoch).slice(3);
    if (!this.#resolved.has(this.#root)) {
      let maximum = 0n;
      for (const leaf of this.#leaves.values()) if (leaf.height > maximum) maximum = leaf.height;
      this.#resolved.set(this.#root, {
        height: maximum + 1n,
        dependencies: [...this.#leaves.entries()].map(
          ([actorId, leaf]) => `${actorId}:${leaf.counter}`,
        ),
      });
    }
  }

  /** Resolve and, when it resolves, apply in one step. */
  advance(group: ClockGroup, rootHex: string, claimed: Context): ResolvedContext | undefined {
    const context = this.resolve(rootHex, claimed);
    if (context !== undefined) this.apply(group, context);
    return context;
  }

  copy(): Clock {
    const copy = new Clock(this.#epoch);
    copy.#leaves = new Map(this.#leaves);
    copy.#heights = new Map(this.#heights);
    copy.#trie = this.#trie;
    copy.#resolved = new Map(this.#resolved);
    copy.#root = this.#root;
    copy.#usable = this.#usable;
    return copy;
  }

  snapshot(groupIds: readonly string[]): ClockSnapshot {
    return {
      epoch: this.#epoch.toString(),
      usable: this.#usable,
      root: this.#root,
      leaves: [...this.#leaves.entries()].map(([actorId, leaf]) => [
        actorId,
        leaf.counter.toString(),
        leaf.height.toString(),
      ]),
      heights: groupIds.map((id) => this.#heights.get(id)?.toString() ?? null),
    };
  }
}
