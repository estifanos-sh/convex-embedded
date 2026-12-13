import { Reader } from "../lib/reader";
import { Rank as Held } from "../sequence/chunk/rank";
import { Reference } from "../sequence/room/reference";
import type { QueryCtx } from "./server";
import type { Ranked } from "../../../../docs/spec/sync/peers.yaml";

/** {@link Ranked} */
export class Frames {
  readonly #frames = new Map<string, ReadonlyMap<string, Reference>>();

  constructor(private readonly db: QueryCtx["db"]) {}

  /** {@link Ranked} */
  async ranks(
    writer: string,
    counters: readonly number[],
    room: string,
  ): Promise<Map<number, Held>> {
    const ranks = new Map<number, Held>();
    for (const counter of counters) {
      const reference = (await this.framed(writer, counter)).get(room);
      if (reference !== undefined)
        ranks.set(counter, Held.room(Held.roomed(room), reference.rank(0)));
    }
    return ranks;
  }

  /** {@link Ranked} */
  async framed(writer: string, counter: number): Promise<ReadonlyMap<string, Reference>> {
    const key = `${writer}:${counter}`;
    const known = this.#frames.get(key);
    if (known !== undefined) return known;
    const frames = new Map<string, Reference>();
    for (const { room, reference } of await this.db
      .query("roomRecords")
      .withIndex("by_record", (q) => q.eq("writer", writer).eq("counter", counter))
      .collect())
      frames.set(room, Reference.decode(new Reader(new Uint8Array(reference))));
    this.#frames.set(key, frames);
    return frames;
  }
}
