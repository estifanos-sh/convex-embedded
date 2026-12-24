import { hostedError } from "../lib/error";
import { Reader } from "../lib/reader";
import { Rank as Held } from "../sequence/chunk/rank";
import { Reference } from "../sequence/room/reference";
import type { Filed, Verified, Folded } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Verified} */
export interface Framed {
  readonly reference: Reference;
  readonly bytes: ArrayBuffer;
}

/** {@link Verified} */
export class Frames {
  readonly #frames = new Map<string, ReadonlyMap<string, Framed>>();

  /** {@link Folded} */
  async ranks(
    writer: string,
    counters: readonly number[],
    room: string,
  ): Promise<Map<number, { rank: Held; bytes: ArrayBuffer }>> {
    const ranks = new Map<number, { rank: Held; bytes: ArrayBuffer }>();
    for (const counter of counters) {
      const framed = this.framed(writer, counter).get(room);
      if (framed !== undefined)
        ranks.set(counter, {
          rank: Held.room(Held.roomed(room), framed.reference.rank(0)),
          bytes: framed.bytes,
        });
    }
    return ranks;
  }

  /** {@link Verified} */
  know(writer: string, counter: number, frames: ReadonlyMap<string, Framed>): void {
    this.#frames.set(`${writer}:${counter}`, frames);
  }

  /** {@link Filed} */
  framed(writer: string, counter: number): ReadonlyMap<string, Framed> {
    const framed = this.#frames.get(`${writer}:${counter}`);
    if (framed === undefined)
      throw hostedError("EMBEDDED_INVARIANT", "a fold ranks a record its call does not carry");
    return framed;
  }

  /** {@link Verified} */
  static decode(this: void, bytes: ArrayBuffer): Framed {
    return { reference: Reference.decode(new Reader(new Uint8Array(bytes))), bytes };
  }
}
