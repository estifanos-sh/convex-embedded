/**
 * Context roots bind epoch and actor clock, matching `crates/merge/src/engine/context.rs`.
 * Field lineage is checked by hosted admission, not by this derivation.
 */

import { ClockTrie, contextRoot, type ClockEntry } from "./clock.js";
import { hex } from "./identity.js";
import type { ContextLeaf } from "./author.js";

const ACTOR_BYTES = 16;
const LINEAGE = new Uint8Array(32);

/** One group as the clock reads it: who wrote it, its counter, and the context it claims. */
export type ClockGroup = {
  readonly id: string;
  readonly actorId: string;
  readonly counter: string;
};

/** What a claimed context resolves to: where it places the group and what the group stands on. */
export type ResolvedContext = {
  readonly height: bigint;
  readonly dependencies: readonly string[];
};

/**
 * A clock at rest, as the deployment keeps it beside a checkpoint so the next import restores it
 * instead of re-deriving every intermediate root. `heights` is indexed like the checkpoint's
 * frames: the height each group was placed at, or `null` for one whose context never resolved.
 * Private to whoever stored it: it is not a wire shape and a checkpoint without one still imports
 * by replay.
 */
export type ClockSnapshot = {
  readonly epoch: string;
  readonly usable: boolean;
  readonly root: string;
  readonly leaves: readonly [actorId: string, counter: string, height: string][];
  readonly heights: readonly (string | null)[];
};

const actorBytes = (actor: string): Uint8Array | null => {
  if (actor.length !== ACTOR_BYTES * 2 || !/^[0-9a-f]+$/.test(actor)) return null;
  const out = new Uint8Array(ACTOR_BYTES);
  for (let index = 0; index < ACTOR_BYTES; index += 1) {
    out[index] = Number.parseInt(actor.slice(index * 2, index * 2 + 2), 16);
  }
  return out;
};

const digits = (counter: string): bigint | null => {
  if (!/^[0-9]+$/.test(counter)) return null;
  return BigInt(counter);
};

/** The published root is `cc_` plus the digest; the wire carries the digest alone. */
const digest = (epoch: bigint, trie: ClockTrie): string =>
  trie.contextRoot(LINEAGE, epoch).slice(3);

/** The group a context leaf names, spelled as the engine keys groups. */
export const leafGroupId = (leaf: ContextLeaf): string => `${hex(leaf.actor)}:${leaf.counter}`;

/** The root the wire carries for `claimed` at `epoch`, as `resolve` recomputes it. */
export const claimedContextRoot = (epoch: bigint, claimed: readonly ContextLeaf[]): string =>
  contextRoot(LINEAGE, epoch, claimed).slice(3);

/**
 * Resolve a claimed context against the heights `heightOf` knows: every leaf names a distinct
 * actor's group at the height it was placed, and the leaves digest to the root. `undefined` when
 * the claim does not hold; the caller decides whether a leaf it cannot find is early or wrong.
 */
export const resolveClaimedContext = (
  epoch: bigint,
  contextRootHex: string,
  claimed: readonly ContextLeaf[],
  heightOf: (groupId: string) => bigint | undefined,
): ResolvedContext | undefined => {
  let maximum = 0n;
  const dependencies: string[] = [];
  const seen = new Set<string>();
  for (const leaf of claimed) {
    const id = leafGroupId(leaf);
    const actor = hex(leaf.actor);
    if (seen.has(actor) || heightOf(id) !== leaf.height) return undefined;
    seen.add(actor);
    dependencies.push(id);
    if (leaf.height > maximum) maximum = leaf.height;
  }
  if (claimedContextRoot(epoch, claimed) !== contextRootHex) return undefined;
  return { height: maximum + 1n, dependencies };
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
export class ContextClock {
  readonly #epoch: bigint;
  #leaves = new Map<string, ClockEntry>();
  #heights = new Map<string, bigint>();
  #trie = ClockTrie.EMPTY;
  #resolved = new Map<string, ResolvedContext>();
  #root: string;
  #usable = true;

  constructor(epoch: bigint) {
    this.#epoch = epoch;
    this.#root = digest(epoch, this.#trie);
    this.#resolved.set(this.#root, { height: 1n, dependencies: [] });
  }

  get root(): string {
    return this.#root;
  }

  get usable(): boolean {
    return this.#usable;
  }

  /** The leaves this clock's root digests, sorted by actor, for the next group authored here. */
  leaves(): ContextLeaf[] {
    return [...this.#leaves.entries()]
      .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
      .map(([, leaf]) => leaf);
  }

  /** Resolve the context a group claims: its leaves, all applied at the heights they name. */
  resolve(contextRootHex: string, claimed: readonly ContextLeaf[]): ResolvedContext | undefined {
    if (!this.#usable) return undefined;
    const cached = this.#resolved.get(contextRootHex);
    if (cached !== undefined) return cached;
    const context = resolveClaimedContext(this.#epoch, contextRootHex, claimed, (id) =>
      this.#heights.get(id),
    );
    if (context !== undefined) this.#resolved.set(contextRootHex, context);
    return context;
  }

  /**
   * Whether a claimed context names work this clock has not applied. Such a context is not wrong,
   * only early: the group it names may still arrive, so the claim is deferred rather than refused.
   */
  missing(claimed: readonly ContextLeaf[]): boolean {
    return claimed.some((leaf) => !this.#heights.has(leafGroupId(leaf)));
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
    this.#root = digest(this.#epoch, this.#trie);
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
  advance(
    group: ClockGroup,
    contextRootHex: string,
    claimed: readonly ContextLeaf[],
  ): ResolvedContext | undefined {
    const context = this.resolve(contextRootHex, claimed);
    if (context !== undefined) this.apply(group, context);
    return context;
  }

  copy(): ContextClock {
    const copy = new ContextClock(this.#epoch);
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

  static restore(snapshot: ClockSnapshot, groupIds: readonly string[]): ContextClock {
    if (snapshot.heights.length !== groupIds.length) {
      throw new Error("clock snapshot does not cover its checkpoint");
    }
    const clock = new ContextClock(BigInt(snapshot.epoch));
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
}
