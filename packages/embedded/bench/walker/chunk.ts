/**
 * The TypeScript half of the chunk core's parity (`bench/merge/src/merge/chunk.rs` is the Rust
 * half): `kinds <seeds>` every kind through a field's render, nested containers among them
 * (`chunkkinds.ts`), recorded and finished by the component's module and rendered by its
 * TypeScript. Every line must match the Rust core's.
 */
import { Tie } from "../../src/sequence/chunk/tie";
import { Kinds } from "./chunkkinds";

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

/** The tie of the writer a check mints under where it names no device of its own. */
export const TIE = new Tie(0x5eed7e1e, 1);

export class ChunkParity {
  /** Prints the lines; false when a search failed. */
  static run(this: void, args: readonly string[]): boolean {
    const [command, seeds = "0"] = args;
    if (command === "kinds") return Kinds.run(Number(seeds));
    return false;
  }
}
