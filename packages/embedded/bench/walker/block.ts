/** {@link Carried}: inputs `Block.encode` packs at LZ4's edges, for `scale/block.rs` to unpack. */
import { writeFileSync } from "node:fs";
import { join } from "node:path";

import { Block } from "../../src/lib/block";
import { Writer } from "../../src/lib/writer";
import type { Carried } from "../../../../docs/spec/fields/feeds.yaml";

export class BlockCases {
  #state = 0x9e3779b9;

  #next(): number {
    let x = this.#state;
    x ^= x << 13;
    x ^= x >>> 17;
    x ^= x << 5;
    this.#state = x >>> 0;
    return this.#state;
  }

  #random(length: number, alphabet = 256): Uint8Array {
    return Uint8Array.from({ length }, () => this.#next() % alphabet);
  }

  static #period(length: number, period: number): Uint8Array {
    return Uint8Array.from({ length }, (_, at) => 97 + (at % period));
  }

  /** `head`, a copy of `copied` bytes of it from `distance` back, then `tail` random bytes. */
  #copied(head: number, distance: number, copied: number, tail: number): Uint8Array {
    const out = new Uint8Array(head + copied + tail);
    out.set(this.#random(head));
    for (let at = head; at < head + copied; at++) out[at] = out[at - distance] ?? 0;
    out.set(this.#random(tail), head + copied);
    return out;
  }

  #snapshots(count: number): Uint8Array {
    return Writer.encode((out) => {
      for (let at = 0; at < count; at++) {
        out.bool(at % 3 === 0);
        if (at % 3 === 0) out.bytes(this.#random(16));
        out.bytes(Uint8Array.of(1, 2, 3, 4, 0, 0, 0, at & 0xff));
        out.bytes(new TextEncoder().encode(`{"tops":[${at}],"writer":"w-${at % 7}"}`));
        out.count(2);
        out.bytes(this.#random(40, 4));
        out.bytes(new TextEncoder().encode(`Document ${at} with a title of some length here`));
        out.count(1);
        out.str("documents");
        out.str(`jd7${(at * 7919).toString(36).padStart(29, "0")}`);
        out.str(`documents|${(at % 5).toString(16).padStart(16, "0")}${at.toString(16)}`);
      }
    });
  }

  #inputs(): [string, Uint8Array][] {
    const inputs: [string, Uint8Array][] = [];
    for (let length = 0; length <= 300; length++)
      inputs.push(
        [`random ${length}`, this.#random(length)],
        [`one byte ${length}`, new Uint8Array(length).fill(length & 0xff)],
        [`period ${length}`, BlockCases.#period(length, 1 + (length % 7))],
        [`two letters ${length}`, this.#random(length, 2)],
      );
    for (const literals of [14, 15, 16, 269, 270, 271, 525])
      inputs.push([`literals ${literals}`, this.#copied(literals, literals, 64, 16)]);
    for (const extra of [14, 15, 16, 269, 270, 271, 525])
      inputs.push([`match ${4 + extra}`, this.#copied(32, 32, 4 + extra, 16)]);
    for (const tail of [4, 5, 6, 7, 12, 13])
      inputs.push(
        [`tail ${tail}`, this.#copied(32, 32, 40, tail)],
        [`short tail ${tail}`, this.#copied(12, 12, 1, tail)],
      );
    for (const distance of [1, 2, 3, 65_534, 65_535, 65_536, 70_000])
      inputs.push([
        `distance ${distance}`,
        this.#copied(Math.max(distance, 16), distance, 300, 20),
      ]);
    inputs.push(
      ["zeros 1048576", new Uint8Array(1 << 20)],
      ["period 200000", BlockCases.#period(200_000, 3)],
      ["three letters 200000", this.#random(200_000, 3)],
      ["snapshots 64", this.#snapshots(64)],
      ["snapshots 640", this.#snapshots(640)],
    );
    return inputs;
  }

  /** Writes `<dir>/block.cases`: `count(n) (str(label) bytes(raw) bytes(block))*`. */
  static write(this: void, dir: string): void {
    const inputs = new BlockCases().#inputs();
    const cases = Writer.encode((out) => {
      out.count(inputs.length);
      for (const [label, raw] of inputs) {
        out.str(label);
        out.bytes(raw);
        out.bytes(Block.encode(raw));
      }
    });
    writeFileSync(join(dir, "block.cases"), cases);
    process.stdout.write(`block: ${inputs.length} inputs packed\n`);
  }
}
