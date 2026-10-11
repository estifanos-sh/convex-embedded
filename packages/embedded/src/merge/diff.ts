import { EmbeddedInvalidArgumentError } from "../lib/error";
import { record } from "../lib/record";
import { mergeValue, valueKey } from "./value.js";
import type { FieldKind } from "./editor";
import { Myers } from "./myers";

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
 * deployment verifies one group.
 */
export class Diff {
  readonly changes: readonly Change[];

  constructor(kind: FieldKind, base: unknown, written: unknown) {
    this.changes = Object.freeze(this.#changes(kind, base, written));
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
    const changes: Member[] = [];
    for (const [key, value] of before)
      if (!after.has(key)) changes.push({ type: "member", add: false, value });
    for (const [key, value] of after)
      if (!before.has(key)) changes.push({ type: "member", add: true, value });
    return changes
      .map((change) => ({ change, key: valueKey(mergeValue(change.value)) }))
      .sort((left, right) => compare(left.key, right.key))
      .map(({ change }) => Object.freeze(change));
  }

  #map(base: unknown, written: unknown): Change[] {
    const before = object(base, "base");
    const after = object(written, "written");
    const keys = [...new Set([...Object.keys(before), ...Object.keys(after)])].sort(compare);
    const changes: Key[] = [];
    for (const key of keys) {
      const had = Object.hasOwn(before, key);
      const has = Object.hasOwn(after, key) && after[key] !== undefined;
      if (!has) {
        if (had) changes.push(Object.freeze({ type: "key", key }));
        continue;
      }
      if (had && valueKey(mergeValue(before[key])) === valueKey(mergeValue(after[key]))) continue;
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
    if (prefix > 0 && high(base.charCodeAt(prefix - 1))) prefix -= 1;
    if (suffix > 0 && low(base.charCodeAt(base.length - suffix))) suffix -= 1;
    const removed = codePoints(base, prefix, base.length - suffix);
    const inserted = codePoints(written, prefix, written.length - suffix);
    if (removed.length === 0 && inserted.length === 0) return [];
    const offset = scalars(base, prefix);
    const hunks = this.#window(removed, inserted) ?? [
      { index: 0, remove: removed.length, insert: written.slice(prefix, written.length - suffix) },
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
    removed: Uint32Array,
    inserted: Uint32Array,
  ): { index: number; remove: number; insert: string }[] | undefined {
    if (removed.length === 0 || inserted.length === 0) return undefined;
    const edits = new Myers(
      removed,
      inserted,
      DIFF_WORK * (removed.length + inserted.length),
    ).script();
    if (edits === undefined) return undefined;
    const hunks: { index: number; remove: number; insert: string }[] = [];
    for (const edit of edits) {
      const open = hunks.at(-1);
      const reaches = open !== undefined && open.index + open.remove === edit.at;
      const hunk = reaches ? open : { index: edit.at, remove: 0, insert: "" };
      if (!reaches) hunks.push(hunk);
      if (edit.remove) hunk.remove += 1;
      else hunk.insert += String.fromCodePoint(edit.scalar);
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

/**
 * The code points of `value`'s code units `from ..< to`, read as `Array.from` reads them: a pair
 * as one, a lone surrogate as itself.
 */
function codePoints(value: string, from: number, to: number): Uint32Array {
  let length = 0;
  for (let at = from; at < to; length += 1) at += (value.codePointAt(at) ?? 0) > 0xffff ? 2 : 1;
  const points = new Uint32Array(length);
  for (let at = from, index = 0; at < to; index += 1) {
    const point = value.codePointAt(at) ?? 0;
    points[index] = point;
    at += point > 0xffff ? 2 : 1;
  }
  return points;
}

/**
 * The scalars `value` holds, counted as `Array.from` counts them (a pair as one, a lone surrogate
 * as itself) without building the array.
 */
export function scalarLength(value: string): number {
  let length = 0;
  for (let at = 0; at < value.length; length += 1)
    at += (value.codePointAt(at) ?? 0) > 0xffff ? 2 : 1;
  return length;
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
