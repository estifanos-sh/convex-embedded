import { Branch } from "../../src/sequence/branch";
import { Log } from "../../src/sequence/log";
import type { Subject } from "./subject";
import type { Patch, Txn } from "./trace";

const encoder = new TextEncoder();

/**
 * The sequenced protocol's merge in TypeScript (`src/sequence`), as the deployment runs it: each
 * patch an event standing on the one before, merged into the field's branch by Eg-walker's
 * partial replay. Its update is the feed entry's size, as the native race's `Sequenced::entry`
 * spells it.
 */
export class WalkerSubject implements Subject {
  readonly name = "walker";
  readonly encodes = false;
  #log = new Log<string>();
  #branch = new Branch<string>();

  static async open(): Promise<WalkerSubject> {
    return new WalkerSubject();
  }

  reset(): void {
    this.#log = new Log<string>();
    this.#branch = new Branch<string>();
  }

  /** Append `patches` as events standing on `parents`; answers the frontier after them. */
  #push(parents: readonly number[], patches: readonly Patch[]): number[] {
    let version = [...parents];
    for (const [pos, remove, insert] of patches) {
      if (remove > 0) {
        const start = this.#log.push(version, {
          kind: "delete",
          pos,
          len: remove,
          forward: true,
          content: [],
        });
        version = [start + remove - 1];
      }
      if (insert !== "") {
        const content = Array.from(insert);
        const start = this.#log.push(version, { kind: "insert", pos, content });
        version = [start + content.length - 1];
      }
    }
    return version;
  }

  apply(patch: Patch): void {
    this.#branch.merge(this.#log, this.#push(this.#branch.version, [patch]));
  }

  update(patch: Patch): number {
    this.apply(patch);
    const [pos, remove, insert] = patch;
    // Replica, counter and base deltas, then the position, the length and the text.
    const varint = (value: number): number => (value < 0x80 ? 1 : value < 0x4000 ? 2 : 3);
    const bytes = encoder.encode(insert).length;
    return 3 + varint(pos * 2) + varint(remove * 2 + 1) + (bytes > 0 ? varint(bytes) + bytes : 0);
  }

  /**
   * Sequence a concurrent trace's transactions as the deployment does records: append each one's
   * events on its parents' frontiers and merge them into the head.
   */
  sequence(txns: readonly Txn[]): void {
    const lasts: number[][] = [];
    for (const txn of txns) {
      const union = txn.parents.flatMap((parent) => lasts[parent] ?? []);
      const parents = txn.parents.length > 1 ? this.#log.history.dominators(union) : union;
      const version = this.#push(parents, txn.patches);
      this.#branch.merge(this.#log, version);
      lasts.push(version);
    }
  }

  /** The field replayed from its log alone, as a replica without its state loads it. */
  checkout(): string {
    return Branch.checkout(this.#log, []).content.toArray().join("");
  }

  save(): Uint8Array {
    return encoder.encode(this.text());
  }

  load(saved: Uint8Array): void {
    this.reset();
    const content = Array.from(new TextDecoder().decode(saved));
    this.#branch.content.insert(0, content);
  }

  text(): string {
    return this.#branch.content.toArray().join("");
  }
}
