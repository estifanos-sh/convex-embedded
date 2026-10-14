import { type Logged, Push } from "../../sequence/text/push";
import type { QueryCtx } from "../server";
import { Log } from "./log";

/**
 * The log rows a push or a sequencer batch reads, contiguous from the lowest seq a record's branch
 * needed through `head`, with the rows a batch appends.
 */
export class Rows {
  #rows: Logged[] = [];
  #start: number;

  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
    head: number,
  ) {
    this.#start = head + 1;
  }

  async #load(from: number): Promise<void> {
    if (from >= this.#start) return;
    const earlier = await new Log(this.db, this.field).range(from - 1, this.#start - 1);
    this.#rows = [...earlier, ...this.#rows];
    this.#start = from;
  }

  /** The rows past `seq`. */
  async since(seq: number): Promise<Logged[]> {
    await this.#load(seq + 1);
    return this.#rows.filter((row) => row.seq > seq);
  }

  /** The row at `seq`, when the log keeps it. */
  async at(seq: number): Promise<Logged | undefined> {
    await this.#load(seq);
    return this.#rows.find((row) => row.seq === seq);
  }

  /**
   * The seq `writer`'s text branch loads from (§4.4's fixpoint): past `from`, lowered below the
   * base of every own entry these rows hold past it, repeated over the rows each lowering uncovers,
   * but never below `kept`, the oldest seq the field still builds. Each row is read once.
   */
  async floor(writer: Uint8Array, from: number, kept: number): Promise<number> {
    let floor = from;
    let uncovered = await this.since(floor);
    for (;;) {
      const lower = Push.floor(writer, floor, uncovered, kept) - 1;
      if (lower >= floor) return floor + 1;
      uncovered = (await this.since(lower)).filter((row) => row.seq <= floor);
      floor = lower;
    }
  }

  append(row: Logged): void {
    this.#rows.push(row);
  }
}
