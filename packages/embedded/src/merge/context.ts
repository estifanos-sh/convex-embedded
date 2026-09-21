/**
 * Context roots bind epoch and actor clock, matching `crates/merge/src/engine/context.rs`.
 * Field lineage is checked by hosted admission, not by this derivation.
 */

import { u64be } from "./bytes.js";
import { compareBytes, concat, hex } from "./identity.js";
import { refuse } from "./refusal.js";
import { ClockTrie, type ClockEntry } from "./trie.js";

/** The one lineage every context root is digested over; hosted admission scopes fields. */
export const LINEAGE = new Uint8Array(32);

/** `actor 16 || throughCounter 8 || terminalHeight 8`. */
export const CONTEXT_LEAF_BYTES = 32;
/** One leaf per actor the author had applied, bounded as the checkpoint clock is. */
export const MAX_CONTEXT_LEAVES = 4096;

/** One actor's leaf of the clock a group was authored against. */
export type ContextLeaf = ClockEntry;

/** What a claimed context resolves to: where it places the group and what the group stands on. */
export type ResolvedContext = {
  readonly height: bigint;
  readonly dependencies: readonly string[];
};

/**
 * The context one group claims: the leaves its author had applied, sorted by actor.
 *
 * The wire commits to the root the leaves digest to rather than to a dependency array, so a
 * group's causal placement is proven — only a set the reader has actually held can produce the
 * root — rather than trusted.
 */
export class Context {
  readonly leaves: readonly ContextLeaf[];

  constructor(leaves: readonly ContextLeaf[]) {
    this.leaves = leaves;
  }

  /** The leaves that follow a group's operations on the wire, ascending by actor. */
  static decode(bytes: Uint8Array): Context {
    if (bytes.length % CONTEXT_LEAF_BYTES !== 0) refuse("trailingBytes");
    const count = bytes.length / CONTEXT_LEAF_BYTES;
    if (count > MAX_CONTEXT_LEAVES) refuse("nonCanonical");
    const leaves: ContextLeaf[] = [];
    for (let index = 0; index < count; index += 1) {
      const at = index * CONTEXT_LEAF_BYTES;
      const actor = bytes.slice(at, at + 16);
      const previous = leaves.at(-1);
      if (previous !== undefined && compareBytes(previous.actor, actor) >= 0) {
        refuse("nonCanonical");
      }
      const view = new DataView(bytes.buffer, bytes.byteOffset + at, CONTEXT_LEAF_BYTES);
      leaves.push({
        actor,
        counter: view.getBigUint64(16, false),
        height: view.getBigUint64(24, false),
      });
    }
    return new Context(leaves);
  }

  encode(): Uint8Array {
    if (this.leaves.length > MAX_CONTEXT_LEAVES) refuse("limitExceeded");
    return concat(
      ...this.leaves.map((leaf) => concat(leaf.actor, u64be(leaf.counter), u64be(leaf.height))),
    );
  }

  /** The groups the leaves name, spelled as the engine keys groups. */
  get groupIds(): string[] {
    return this.leaves.map((leaf) => `${hex(leaf.actor)}:${leaf.counter}`);
  }

  /** The published root is `cc_` plus the digest; the wire carries the digest alone. */
  root(epoch: bigint): string {
    return ClockTrie.of(this.leaves).root(LINEAGE, epoch).slice(3);
  }

  /**
   * Resolve against the heights `heightOf` knows: every leaf names a distinct actor's group at the
   * height it was placed, and the leaves digest to `rootHex`. `undefined` when the claim does not
   * hold; the caller decides whether a leaf it cannot find is early or wrong.
   */
  resolve(
    epoch: bigint,
    rootHex: string,
    heightOf: (groupId: string) => bigint | undefined,
  ): ResolvedContext | undefined {
    let maximum = 0n;
    const dependencies: string[] = [];
    const seen = new Set<string>();
    for (const leaf of this.leaves) {
      const actor = hex(leaf.actor);
      const id = `${actor}:${leaf.counter}`;
      if (seen.has(actor) || heightOf(id) !== leaf.height) return undefined;
      seen.add(actor);
      dependencies.push(id);
      if (leaf.height > maximum) maximum = leaf.height;
    }
    if (this.root(epoch) !== rootHex) return undefined;
    return { height: maximum + 1n, dependencies };
  }
}
