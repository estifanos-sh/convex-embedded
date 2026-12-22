import { point } from "../point";
import { type Covered, type Diff } from "./keyed";
import type { Reader } from "../../lib/reader";
import type { Writer as Bytes } from "../../lib/writer";
import { NONE, type Rows } from "./rows";
import { type Seen } from "./seen";
import type { Work } from "./work";
import type { Exact } from "../../../../../docs/spec/fields/conflicts.yaml";
import type { Positioned, Purged } from "../../../../../docs/spec/fields/merge.yaml";

/** {@link Exact} */
export class Count {
  entries: Diff[] = [];
  #total = 0n;
  #collapsed = false;

  encode(out: Bytes): void {
    const total = new Uint8Array(16);
    let rest = BigInt.asUintN(128, this.#total);
    for (let at = 15; at >= 0; at--) {
      total[at] = Number(rest & 0xffn);
      rest >>= 8n;
    }
    out.raw(total);
    out.bool(this.#collapsed || this.entries.length > 0);
  }

  static decode(reader: Reader): Count {
    const out = new Count();
    let total = 0n;
    for (const byte of reader.take(16)) total = (total << 8n) | BigInt(byte);
    out.#total = BigInt.asIntN(128, total);
    out.#collapsed = reader.bool();
    return out;
  }

  push(rows: Rows, row: number, index: number, diff: number): void {
    const at = point(this.entries, ([by, on]) => rows.order(by, on, row, index) < 0);
    this.entries.splice(at, 0, [row, index, diff]);
    this.#total += BigInt(diff);
  }

  #span(rows: Rows, row: number): readonly [number, number] {
    return [
      point(this.entries, ([by, on]) => rows.order(by, on, row, 0) < 0),
      point(this.entries, ([by, on]) => rows.order(by, on, row, NONE) <= 0),
    ];
  }

  drop(rows: Rows, row: number, index: number): void {
    const [low, high] = this.#span(rows, row);
    for (let at = low; at < high; at++) {
      const entry = this.entries[at];
      if (entry?.[1] === index) {
        this.entries.splice(at, 1);
        this.#total -= BigInt(entry[2]);
        return;
      }
    }
  }

  take(rows: Rows, row: number): Diff[] {
    const [low, high] = this.#span(rows, row);
    const taken = this.entries.splice(low, high - low);
    for (const [, , diff] of taken) this.#total -= BigInt(diff);
    return taken;
  }

  put(rows: Rows, taken: readonly Diff[]): void {
    for (const [row, index, diff] of taken) this.push(rows, row, index, diff);
  }

  get empty(): boolean {
    return this.entries.length === 0 && !this.#collapsed;
  }

  reached(rows: Rows, seen: Seen, work: Work): boolean {
    if (this.#collapsed) return true;
    for (const [row] of this.entries) {
      if (seen.knows(rows.meta(row))) return true;
      work.corrected += 1;
    }
    return false;
  }

  /** {@link Positioned} */
  value(rows: Rows, seen: Seen, work: Work): number {
    let sum = this.#total;
    for (const row of rows.unknown(seen)) {
      work.corrected += 1;
      const [low, high] = this.#span(rows, row);
      for (let at = low; at < high; at++) sum -= BigInt(this.entries[at]?.[2] ?? 0);
    }
    return Number(sum);
  }

  /** {@link Purged} */
  purge(covered: Covered): void {
    const held = this.entries.length;
    this.entries = this.entries.filter(([row]) => !covered(row));
    if (this.entries.length !== held) this.#collapsed = true;
  }
}
