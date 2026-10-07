import { Clock } from "../../src/merge/clock";
import { Frame } from "../../src/merge/frame";
import { hex, unhex } from "../../src/merge/identity";
import { groupId } from "./typist";

export const WRITERS = [unhex("ab".repeat(16)), unhex("cd".repeat(16)), unhex("ef".repeat(16))];
const KEYS = 8;
/** A value about a kilobyte long, so a few rounds of overwrites pass the image floor. */
const VALUE = "v".repeat(1024);

/** Three writers each overwriting the same keys `rounds` times from round `from`, a group each. */
export class Overwrites {
  readonly #clock = new Clock(new Uint8Array(32));
  readonly #counters = WRITERS.map(() => 0n);
  #round = 0;

  rounds(count: number): Uint8Array[] {
    const frames: Uint8Array[] = [];
    for (const until = this.#round + count; this.#round < until; this.#round += 1) {
      for (const writer of WRITERS.keys())
        frames.push(this.#placed(this.#frame(writer, KEYS, `${this.#round}:${writer}:${VALUE}`)));
    }
    return frames;
  }

  /** One frame of the first writer exactly `bytes` long, its one value padded to fit. */
  sized(bytes: number): Uint8Array {
    const bare = this.#frame(0, 1, "").bytes.length;
    for (let pad = Math.max(0, bytes - bare - 8); pad <= bytes; pad += 1) {
      const frame = this.#frame(0, 1, "v".repeat(pad));
      if (frame.bytes.length === bytes) return this.#placed(frame);
      if (frame.bytes.length > bytes) break;
    }
    throw new Error(`no frame is exactly ${bytes} bytes`);
  }

  #frame(writer: number, keys: number, value: string): Frame {
    const actor = WRITERS[writer] ?? new Uint8Array(16);
    return new Frame(
      {
        groupId: groupId(actor, this.#counters[writer] ?? 0n),
        authorContextRoot: unhex(this.#clock.root),
        witness: this.#clock.witness(hex(actor)),
      },
      Array.from({ length: keys }, (_, key) => ({
        type: "mapAssign" as const,
        address: null,
        key: new TextEncoder().encode(`k${key}`),
        value: { kind: "string" as const, value },
      })),
    );
  }

  #placed(frame: Frame): Uint8Array {
    const writer = WRITERS.findIndex((actor) => hex(actor) === hex(frame.actor));
    this.#counters[writer] = (this.#counters[writer] ?? 0n) + 1n;
    if (this.#clock.advance(frame.group, frame.root, frame.witness) === undefined)
      throw new Error("the group did not place");
    return frame.bytes;
  }
}
