/** {@link DiffLaw} */
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError } from "../lib/error";
import { checkFits } from "./fits";
import type { Change } from "./op";
import type { Text } from "./text/delta";
import {
  compareStrings,
  equalValues,
  valueField,
  valueItems,
  valueObject,
  valueText,
} from "./values";
import { type Window, Windows, windows } from "./windows";
import type { Diff as DiffLaw } from "../../../../docs/spec/fields/kinds.yaml";

/** {@link DiffLaw} */
export function cut(base: string, written: string): [Windows<number>, Text[]] {
  const [old, now] = [Array.from(base), Array.from(written)];
  const changes: Text[] = [];
  const cuts: [Window, number][] = [];
  let minted = 0;
  for (const window of windows(old, now)) {
    if (window.to > window.from)
      changes.push({ kind: "delete", rank: window.at, len: window.to - window.from });
    if (window.len > 0)
      changes.push({
        kind: "insert",
        rank: window.at,
        text: now.slice(window.at, window.at + window.len).join(""),
      });
    cuts.push([window, minted]);
    minted += window.len;
  }
  return [new Windows(old.length, now.length, cuts), changes];
}

type Stretch = readonly [number, number, Value];

export type Rendered = readonly [number, number, string, Value];

class Painted {
  #at = 0;

  constructor(private readonly stretches: readonly Stretch[]) {}

  at(position: number): Value | undefined {
    const stretches = this.stretches;
    while ((stretches[this.#at]?.[1] ?? Number.POSITIVE_INFINITY) <= position) this.#at++;
    const stretch = stretches[this.#at];
    return stretch !== undefined && stretch[0] <= position ? stretch[2] : undefined;
  }
}

function painted(marks: readonly (readonly [number, number, Value, number])[]): Stretch[] {
  const ends: (readonly [number, number])[] = [];
  for (const [from, to, , order] of marks)
    if (from < to) {
      ends.push([from, order]);
      ends.push([to, -1 - order]);
    }
  ends.sort((a, b) => a[0] - b[0]);
  const open = new Set<number>();
  const heap: number[] = [];
  const push = (order: number): void => {
    heap.push(order);
    for (let at = heap.length - 1; at > 0;) {
      const up = (at - 1) >> 1;
      if ((heap[up] ?? 0) >= (heap[at] ?? 0)) break;
      [heap[up], heap[at]] = [heap[at] ?? 0, heap[up] ?? 0];
      at = up;
    }
  };
  const pop = (): void => {
    const last = heap.pop();
    if (last === undefined || heap.length === 0) return;
    heap[0] = last;
    for (let at = 0; ;) {
      const left = 2 * at + 1;
      const right = left + 1;
      let top = at;
      if (left < heap.length && (heap[left] ?? 0) > (heap[top] ?? 0)) top = left;
      if (right < heap.length && (heap[right] ?? 0) > (heap[top] ?? 0)) top = right;
      if (top === at) break;
      [heap[top], heap[at]] = [heap[at] ?? 0, heap[top] ?? 0];
      at = top;
    }
  };
  const byOrder = new Map<number, readonly [number, number, Value, number]>();
  for (const mark of marks) byOrder.set(mark[3], mark);
  const out: Stretch[] = [];
  for (let at = 0; at < ends.length;) {
    const position = ends[at]?.[0] ?? 0;
    for (; at < ends.length && ends[at]?.[0] === position; at++) {
      const order = ends[at]?.[1] ?? 0;
      if (order >= 0) {
        open.add(order);
        push(order);
      } else open.delete(-1 - order);
    }
    while (heap.length > 0 && !open.has(heap[0] ?? 0)) pop();
    const next = ends[at]?.[0];
    const top = heap[0];
    if (next !== undefined && next > position && top !== undefined) {
      const value = byOrder.get(top)?.[2] ?? null;
      const last = out.at(-1);
      if (last !== undefined && last[1] === position && last[2] === value)
        out[out.length - 1] = [last[0], next, value];
      else out.push([position, next, value]);
    }
  }
  return out;
}

function index(value: Value | undefined): number {
  if (typeof value === "number" && Number.isInteger(value) && value >= 0 && value < 2 ** 32)
    return value;
  throw new EmbeddedInvalidArgumentError(
    "a mark's from and to are character offsets: nonnegative integers",
  );
}

/** {@link DiffLaw} */
export function richChanges(base: Value | undefined, value: Value | undefined): Change[] {
  const written = value ?? { marks: [], text: "" };
  checkFits({ kind: "rich" }, written);
  if (valueObject(written) === undefined)
    throw new EmbeddedInvalidArgumentError("a rich text's value is { text, marks }");
  const text = valueText(valueField(written, "text"));
  const [windows, texts] = cut(valueText(valueField(base ?? {}, "text")), text);
  const changes: Change[] = texts;
  const held = valueItems(valueField(base ?? {}, "marks")).flatMap((mark): Rendered[] => {
    const fields = valueObject(mark);
    return fields === undefined
      ? []
      : [
          [
            Number(fields.from),
            Number(fields.to),
            typeof fields.key === "string" ? fields.key : "",
            fields.value ?? null,
          ],
        ];
  });
  for (const [from, to, key, value] of marked(windows, held, written))
    changes.push({ kind: "mark", from, to, key, value, covers: [] });
  return changes;
}

/** {@link DiffLaw} */
export function marked(
  windows: Windows<number>,
  held: readonly Rendered[],
  written: Value,
): [number, number, string, Value | undefined][] {
  const fresh = windows.fresh;
  const shown = new Map<string, Stretch[]>();
  for (const [from, to, key, value] of held) {
    let stretches = shown.get(key);
    if (stretches === undefined) shown.set(key, (stretches = []));
    for (const [lo, hi] of windows.kept(from, to)) stretches.push([lo, hi, value]);
  }
  const marks = new Map<string, (readonly [number, number, Value, number])[]>();
  valueItems(valueField(written, "marks")).forEach((mark, order) => {
    const key = valueText(valueField(mark, "key"));
    let list = marks.get(key);
    if (list === undefined) marks.set(key, (list = []));
    list.push([
      index(valueField(mark, "from")),
      Math.min(index(valueField(mark, "to")), fresh),
      valueField(mark, "value") ?? null,
      order,
    ]);
  });
  const out: [number, number, string, Value | undefined][] = [];
  const keys = [...new Set([...shown.keys(), ...marks.keys()])].sort(compareStrings);
  for (const key of keys) {
    const has = shown.get(key) ?? [];
    const want = painted(marks.get(key) ?? []);
    const cuts = new Set<number>([0, fresh]);
    for (const [from, to] of [...has, ...want]) {
      cuts.add(Math.min(from, fresh));
      cuts.add(Math.min(to, fresh));
    }
    const sorted = [...cuts].sort((a, b) => a - b);
    const [hasAt, wantAt] = [new Painted(has), new Painted(want)];
    let run: [number, number, Value | undefined] | undefined;
    const flush = (): void => {
      if (run !== undefined) out.push([run[0], run[1], key, run[2]]);
      run = undefined;
    };
    for (let at = 0; at + 1 < sorted.length; at++) {
      const from = sorted[at] ?? 0;
      const to = sorted[at + 1] ?? 0;
      const wants = wantAt.at(from);
      if (equalValues(wants, hasAt.at(from))) {
        flush();
        continue;
      }
      if (run !== undefined && equalValues(run[2], wants)) run[1] = to;
      else {
        flush();
        run = [from, to, wants];
      }
    }
    flush();
  }
  return out;
}
