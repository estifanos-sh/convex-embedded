import { Reader } from "../lib/reader";
import { Rank as Held } from "../sequence/chunk/rank";
import { Reference } from "../sequence/room/reference";
import type { QueryCtx } from "./server";
import type { Verified, Folded } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Verified} */
export interface Framed {
  readonly reference: Reference;
  readonly bytes: ArrayBuffer;
}

/** {@link Verified} */
export class Frames {
  readonly #frames = new Map<string, ReadonlyMap<string, Framed>>();

  constructor(private readonly db: QueryCtx["db"]) {}

  /** {@link Folded} */
  async ranks(
    writer: string,
    counters: readonly number[],
    room: string,
  ): Promise<Map<number, { rank: Held; bytes: ArrayBuffer }>> {
    const ranks = new Map<number, { rank: Held; bytes: ArrayBuffer }>();
    for (const counter of counters) {
      const framed = (await this.framed(writer, counter)).get(room);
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

  /** {@link Verified} */
  async framed(writer: string, counter: number): Promise<ReadonlyMap<string, Framed>> {
    const key = `${writer}:${counter}`;
    const known = this.#frames.get(key);
    if (known !== undefined) return known;
    const frames = new Map<string, Framed>();
    for (const { room, reference } of await this.db
      .query("roomRecords")
      .withIndex("by_record", (q) => q.eq("writer", writer).eq("counter", counter))
      .collect())
      frames.set(room, Frames.decode(reference));
    this.#frames.set(key, frames);
    return frames;
  }

  /** {@link Verified} */
  static decode(this: void, bytes: ArrayBuffer): Framed {
    return { reference: Reference.decode(new Reader(new Uint8Array(bytes))), bytes };
  }
}
