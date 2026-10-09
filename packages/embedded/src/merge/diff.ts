import { EmbeddedInvalidArgumentError } from "../lib/error";
import { canonicalJson } from "../lib/hash";
import { record } from "../lib/record";
import { mergeValue, valueKey } from "./value.js";
import type { FieldKind } from "./editor";

/** A text window whose minimal diff needs more hunks than this is one hunk. */
export const DIFF_HUNKS = 64;

/** Comparisons a window's diff may spend per scalar it holds before it is one hunk. */
const DIFF_WORK = 16;

/** One text change: `remove` base scalars from `index` on, then `insert` there. */
export interface Splice {
  readonly type: "splice";
  readonly index: number;
  readonly remove: number;
  readonly insert: string;
}

/** A count's change. */
export interface Delta {
  readonly type: "delta";
  readonly delta: bigint;
}

/** A set member the value gains (`add`) or drops. */
export interface Member {
  readonly type: "member";
  readonly add: boolean;
  readonly value: unknown;
}

/** A map key the value assigns, or drops when `value` is absent. */
export interface Key {
  readonly type: "key";
  readonly key: string;
  readonly value?: unknown;
}

export type Change = Splice | Delta | Member | Key;

/**
 * What a write of one collaborative field changes: the value written, diffed against the field as
 * the mutation found it. Both engines compile the same changes, so the device authors and the
 * deployment verifies one group. `work` counts the comparisons the diff spent.
 */
export class Diff {
  readonly changes: readonly Change[];
  #work = 0;

  constructor(kind: FieldKind, base: unknown, written: unknown) {
    this.changes = Object.freeze(this.#changes(kind, base, written));
  }

  get work(): number {
    return this.#work;
  }

  get empty(): boolean {
    return this.changes.length === 0;
  }

  #changes(kind: FieldKind, base: unknown, written: unknown): Change[] {
    switch (kind) {
      case "text":
        return this.#text(text(base, "base"), text(written, "written"));
      case "count":
        return this.#count(base, written);
      case "set":
        return this.#set(base, written);
      case "doc":
        return this.#map(base, written);
    }
  }

  #count(base: unknown, written: unknown): Change[] {
    const from = integer(base);
    const to = integer(written);
    if (from === undefined || to === undefined)
      throw new EmbeddedInvalidArgumentError("A count field is written as an integer.");
    const delta = to - from;
    return delta === 0n ? [] : [Object.freeze({ type: "delta", delta })];
  }

  #set(base: unknown, written: unknown): Change[] {
    const before = members(base, "base");
    const after = members(written, "written");
    this.#work += before.size + after.size;
    const changes: Member[] = [];
    for (const [key, value] of before)
      if (!after.has(key)) changes.push({ type: "member", add: false, value });
    for (const [key, value] of after)
      if (!before.has(key)) changes.push({ type: "member", add: true, value });
    return changes
      .map((change) => ({ change, key: valueKey(mergeValue(change.value)) }))
      .toSorted((left, right) => compare(left.key, right.key))
      .map(({ change }) => Object.freeze(change));
  }

  #map(base: unknown, written: unknown): Change[] {
    const before = object(base, "base");
    const after = object(written, "written");
    const keys = [...new Set([...Object.keys(before), ...Object.keys(after)])].toSorted(compare);
    this.#work += keys.length;
    const changes: Key[] = [];
    for (const key of keys) {
      const had = Object.hasOwn(before, key);
      const has = Object.hasOwn(after, key) && after[key] !== undefined;
      if (!has) {
        if (had) changes.push(Object.freeze({ type: "key", key }));
        continue;
      }
      if (had && canonicalJson(before[key]) === canonicalJson(after[key])) continue;
      changes.push(Object.freeze({ type: "key", key, value: after[key] }));
    }
    return changes;
  }

  /**
   * The common prefix and suffix are trimmed in code units, then pulled back off any surrogate
   * pair they split, so the window between is whole scalars; only the window is diffed.
   */
  #text(base: string, written: string): Change[] {
    const shorter = Math.min(base.length, written.length);
    let prefix = 0;
    while (prefix < shorter && base.charCodeAt(prefix) === written.charCodeAt(prefix)) prefix += 1;
    let suffix = 0;
    while (
      suffix < shorter - prefix &&
      base.charCodeAt(base.length - 1 - suffix) === written.charCodeAt(written.length - 1 - suffix)
    )
      suffix += 1;
    this.#work += prefix + suffix;
    if (prefix > 0 && high(base.charCodeAt(prefix - 1))) prefix -= 1;
    if (suffix > 0 && low(base.charCodeAt(base.length - suffix))) suffix -= 1;
    const removed = Array.from(base.slice(prefix, base.length - suffix));
    const inserted = Array.from(written.slice(prefix, written.length - suffix));
    if (removed.length === 0 && inserted.length === 0) return [];
    const offset = scalars(base, prefix);
    const hunks = this.#window(removed, inserted) ?? [
      { index: 0, remove: removed.length, insert: inserted.join("") },
    ];
    return hunks.map(({ index, remove, insert }) =>
      Object.freeze({ type: "splice", index: offset + index, remove, insert }),
    );
  }

  /**
   * Myers' greedy diff of the window, or `undefined` once it spends its work budget or needs more
   * than {@link DIFF_HUNKS} hunks: past either the window is one hunk, so no write is quadratic.
   */
  #window(
    removed: readonly string[],
    inserted: readonly string[],
  ): { index: number; remove: number; insert: string }[] | undefined {
    const n = removed.length;
    const m = inserted.length;
    if (n === 0 || m === 0) return undefined;
    const budget = DIFF_WORK * (n + m);
    const max = n + m;
    const v = new Int32Array(2 * max + 1);
    // Round d reads only diagonals of the other parity, so it updates `v` in place, and the
    // backtrack reads round d's input on diagonals -d..d alone, of which diagonal d holds the 0 no
    // round has reached yet: the trace keeps diagonals -d..d - 1.
    const trace: Int32Array[] = [];
    let spent = 0;
    for (let d = 0; d <= max; d += 1) {
      trace.push(v.slice(max - d, max + d));
      for (let k = -d; k <= d; k += 2) {
        const down = k === -d || (k !== d && (v[k - 1 + max] ?? 0) < (v[k + 1 + max] ?? 0));
        let x = down ? (v[k + 1 + max] ?? 0) : (v[k - 1 + max] ?? 0) + 1;
        let y = x - k;
        while (x < n && y < m && removed[x] === inserted[y]) {
          x += 1;
          y += 1;
          spent += 1;
        }
        spent += 1;
        v[k + max] = x;
        if (x >= n && y >= m) {
          this.#work += spent;
          return this.#hunks(trace, removed, inserted, k);
        }
      }
      if (spent > budget) {
        this.#work += spent;
        return undefined;
      }
    }
    this.#work += spent;
    return undefined;
  }

  #hunks(
    trace: readonly Int32Array[],
    removed: readonly string[],
    inserted: readonly string[],
    last: number,
  ): { index: number; remove: number; insert: string }[] | undefined {
    const edits: { at: number; remove: boolean; value: string }[] = [];
    let k = last;
    for (const [d, band] of [...trace.entries()].slice(1).reverse()) {
      const down = k === -d || (k !== d && (band[k - 1 + d] ?? 0) < (band[k + 1 + d] ?? 0));
      const previous = down ? k + 1 : k - 1;
      const px = band[previous + d] ?? 0;
      const py = px - previous;
      if (down) edits.push({ at: px, remove: false, value: inserted[py] ?? "" });
      else edits.push({ at: px, remove: true, value: "" });
      k = previous;
    }
    edits.reverse();
    const hunks: { index: number; remove: number; insert: string }[] = [];
    for (const edit of edits) {
      const open = hunks.at(-1);
      const reaches = open !== undefined && open.index + open.remove === edit.at;
      const hunk = reaches ? open : { index: edit.at, remove: 0, insert: "" };
      if (!reaches) hunks.push(hunk);
      if (edit.remove) hunk.remove += 1;
      else hunk.insert += edit.value;
    }
    return hunks.length > DIFF_HUNKS ? undefined : hunks;
  }
}

function text(value: unknown, what: string): string {
  if (typeof value !== "string")
    throw new EmbeddedInvalidArgumentError(`A text field's ${what} value is a string.`);
  return value;
}

function object(value: unknown, what: string): Record<string, unknown> {
  const found = record(value);
  if (found === undefined || Array.isArray(value))
    throw new EmbeddedInvalidArgumentError(`A document field's ${what} value is an object.`);
  return found;
}

function members(value: unknown, what: string): Map<string, unknown> {
  if (!Array.isArray(value))
    throw new EmbeddedInvalidArgumentError(`A set field's ${what} value is an array.`);
  return new Map(value.map((member: unknown) => [valueKey(mergeValue(member)), member]));
}

function compare(left: string, right: string): number {
  return left < right ? -1 : left > right ? 1 : 0;
}

function high(unit: number): boolean {
  return unit >= 0xd800 && unit <= 0xdbff;
}

function low(unit: number): boolean {
  return unit >= 0xdc00 && unit <= 0xdfff;
}

/** The scalars the first `units` code units of `value` hold. */
function scalars(value: string, units: number): number {
  let count = 0;
  for (let at = 0; at < units; at += 1) if (!low(value.charCodeAt(at))) count += 1;
  return count;
}

/** A count as the exact integer it holds, whether a number or a `bigint` carried it. */
function integer(value: unknown): bigint | undefined {
  if (typeof value === "bigint") return value;
  return typeof value === "number" && Number.isInteger(value) ? BigInt(value) : undefined;
}
