/**
 * The TypeScript half of the chunk core's parity (`bench/merge/src/merge/chunk.rs` is the Rust
 * half): `ahead` a session's return by hand (`chunkahead.ts`); `trees <seeds>` the trees search
 * (`chunktrees.ts`); `keyed <seeds>` the keyed values' search and `keyedhostile` their bounds
 * (`chunkkeyed.ts`); `kinds <seeds>` every kind through a field's render, nested containers among
 * them (`chunkkinds.ts`); `oracle <fixture> [plain]` the keyed register's Lean fixtures
 * (`chunkoracle.ts`). Writes are authored by the engine; every line must match the Rust core's.
 */
import { Writer } from "../../src/sequence/writer";
import { Tie } from "../../src/sequence/chunk/tie";
import { Aheads } from "./chunkahead";
import { Keyed } from "./chunkkeyed";
import { Kinds } from "./chunkkinds";
import { Oracle } from "./chunkoracle";
import { Trees } from "./chunktrees";

/** The seeded generator, the same in both ports. */
export class Random {
  constructor(private state: number) {}

  next(): number {
    this.state = (this.state + 0x6d2b79f5) >>> 0;
    let t = this.state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  }

  below(n: number): number {
    return Math.floor(this.next() * n);
  }
}

export const writer = (index: number): Writer => Writer.replica(`chunk writer ${index}`);

/** The tie of the writer a check mints under where it names no device of its own. */
export const TIE = new Tie(0x5eed7e1e, 1);

export class ChunkParity {
  /** Prints the lines; false when a search failed. */
  static run(this: void, args: readonly string[]): boolean {
    const [command, seeds = "0", flag] = args;
    if (command === "ahead") return Aheads.run();
    if (command === "trees") return flag === undefined && Trees.run(Number(seeds));
    if (command === "keyed") return Keyed.run(Number(seeds));
    if (command === "keyedhostile") return Keyed.hostile();
    if (command === "kinds") return Kinds.run(Number(seeds));
    if (command === "oracle") return Oracle.run(seeds, flag);
    return false;
  }
}
