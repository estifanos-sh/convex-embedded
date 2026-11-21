/**
 * The ingress gates (H3, H10): a store's `Loop` takes `n` and `10n` turns, each handing the core
 * one inbound frame, over a counting artifact. Each gate counts what the turns spend writing their
 * inputs: the bytes of the input buffers the turns were handed, which stay those of one buffer
 * kept across turns, and the moves of a frame's text behind its length, which stay none. Each is
 * one `gate` line, as `run.ts --race scale` reads it.
 */
import { EmbeddedClosedError } from "../../src/lib/error";
import { tmpdir } from "node:os";

import { FileSlot } from "../../src/node/slot";
import { Host } from "../../src/storage/host";
import { Loop, type CoreAddon } from "../../src/storage/loop";

interface Counts {
  bytes: number;
  moves: number;
}

/** An artifact whose core answers every exchange idle, noting the buffers its inputs came in. */
class Counted implements CoreAddon {
  readonly buffers = new Set<ArrayBufferLike>();
  private exchanged: (() => void) | undefined;

  get bytes(): number {
    let bytes = 0;
    for (const buffer of this.buffers) bytes += buffer.byteLength;
    return bytes;
  }

  call(): Uint8Array {
    return Uint8Array.of(0);
  }

  exchange(_monoMs: number, _wallMs: number, inputs: Uint8Array): Uint8Array {
    this.buffers.add(inputs.buffer);
    this.exchanged?.();
    return Uint8Array.of(0, 0, 0);
  }

  close(): void {}

  /** Resolves once the next exchange ran. */
  next(): Promise<void> {
    return new Promise((resolve) => {
      this.exchanged = resolve;
    });
  }
}

export class IngressCost {
  static async run(turns: number): Promise<Counts> {
    const addon = new Counted();
    const loop = new Loop(addon, new Host("Bench", new FileSlot(tmpdir())));
    const copy = Uint8Array.prototype.copyWithin;
    let moves = 0;
    Uint8Array.prototype.copyWithin = function (this: Uint8Array, ...args) {
      moves += 1;
      return copy.apply(this, args);
    };
    try {
      for (let turn = 0; turn < turns; turn++) {
        const exchanged = addon.next();
        // A short ASCII frame, whose most UTF-8 length needs a wider prefix than its own (H10).
        loop.give({ kind: "frame", socket: 1, text: `${"x".repeat(96)}${turn % 10}` });
        await exchanged;
      }
    } finally {
      Uint8Array.prototype.copyWithin = copy;
    }
    // Its core answers no close, so the loop is ended as a failed one is, which frees its ports.
    loop.client.close(new EmbeddedClosedError("the gate ended"));
    await loop.close();
    return { bytes: addon.bytes, moves };
  }

  static async lines(): Promise<{ lines: string[]; flat: boolean }> {
    const n = 100;
    const small = await IngressCost.run(n);
    const large = await IngressCost.run(10 * n);
    const gates = [
      ["H3", "buffers", "input buffer bytes", small.bytes, large.bytes, Infinity],
      ["H10", "moves", "text moves", small.moves, large.moves, 0],
    ] as const;
    const lines = gates.map(([item, name, unit, at, atM, most]) => {
      const pass = at <= most && atM <= most && atM <= 2 * Math.max(at, 1);
      return `gate ${JSON.stringify({ item, gate: `ingress ${name} (TS)`, unit, n, m: 10 * n, at, atM, bound: Number.isFinite(most) ? `<= ${most}` : "<= 2x", pass })}`;
    });
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }
}
