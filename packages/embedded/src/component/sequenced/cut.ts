import { type Infer, v, type Value } from "convex/values";

import { hostedError } from "../../lib/error";
import { Key } from "../../sequence/key";
import type { Path } from "../../sequence/op";
import { type Kind, Schema } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import { Scalars } from "./fragment";
import { Same } from "./same";
import type { Removed, Rendered, Spliced } from "../../../../../docs/spec/fields/log.yaml";

const stepValidator = v.union(v.string(), v.number());

const stretchValidator = v.object({
  from: v.number(),
  to: v.number(),
  key: v.string(),
  value: v.any(),
});

export const cutValidator = v.union(
  v.object({
    kind: v.literal("text"),
    path: v.array(stepValidator),
    rich: v.boolean(),
    offset: v.number(),
    before: v.string(),
    after: v.string(),
    marks: v.optional(v.array(stretchValidator)),
    removed: v.number(),
  }),
  v.object({
    kind: v.literal("key"),
    path: v.array(stepValidator),
    key: v.string(),
    value: v.optional(v.any()),
  }),
  v.object({
    kind: v.literal("member"),
    path: v.array(stepValidator),
    member: v.any(),
    present: v.boolean(),
  }),
  v.object({ kind: v.literal("value"), path: v.array(stepValidator), value: v.optional(v.any()) }),
  v.object({
    kind: v.literal("splice"),
    path: v.array(stepValidator),
    at: v.number(),
    removed: v.number(),
    placed: v.array(v.any()),
  }),
  v.object({
    kind: v.literal("presence"),
    path: v.array(stepValidator),
    present: v.boolean(),
    field: v.any(),
  }),
);
export type Cut = Infer<typeof cutValidator>;

const broken = (what: string) => hostedError("EMBEDDED_INVARIANT", what);

const object = (value: Value | undefined): Record<string, Value | undefined> =>
  Values.object(value ?? {}) ?? {};

const memberKey = (value: Value): string => Key.text(value);

const own = (item: Value | undefined): string => {
  const fields = Values.object(item ?? null);
  if (fields === undefined) return Key.text(item ?? null);
  const { children: _, ...rest } = fields;
  return Key.text(rest);
};

const children = (item: Value | undefined): Value[] | undefined => {
  const held = Values.object(item ?? null)?.children;
  return Array.isArray(held) ? held : undefined;
};

/** {@link Rendered} */
export class Cuts {
  /** {@link Spliced}: a kept node's own cuts first, at its index before, then each splice, last first. */
  static spliced(
    this: void,
    path: readonly (string | number)[],
    before: Value | undefined,
    after: Value | undefined,
  ): Cut[] {
    const from = Array.isArray(before) ? before : [];
    const to = Array.isArray(after) ? after : [];
    const kept = Cuts.#kept(from.map(own), to.map(own));
    const out: Cut[] = [];
    for (const [i, j] of kept) {
      const [held, next] = [children(from[i]), children(to[j])];
      if (held !== undefined || next !== undefined)
        out.push(...Cuts.spliced([...path, i, "children"], held, next));
    }
    const hunks: Cut[] = [];
    let [i0, j0] = [-1, -1];
    for (const [i1, j1] of [...kept, [from.length, to.length] as const]) {
      if (i1 - i0 > 1 || j1 - j0 > 1)
        hunks.push({
          kind: "splice",
          path: [...path],
          at: i0 + 1,
          removed: i1 - i0 - 1,
          placed: to.slice(j0 + 1, j1),
        });
      [i0, j0] = [i1, j1];
    }
    return [...out, ...hunks.reverse()];
  }

  /** {@link Spliced} */
  static #kept(this: void, a: readonly string[], b: readonly string[]): [number, number][] {
    const [n, m] = [a.length, b.length];
    const max = n + m;
    const v = new Int32Array(2 * max + 2);
    const trace: Int32Array[] = [];
    const back = (held: Int32Array, d: number, k: number): number =>
      k === -d || (k !== d && (held[max + k - 1] ?? 0) < (held[max + k + 1] ?? 0)) ? k + 1 : k - 1;
    let end = -1;
    for (let d = 0; d <= max && end < 0; d += 1) {
      trace.push(v.slice());
      for (let k = -d; k <= d; k += 2) {
        let x = (v[max + back(v, d, k)] ?? 0) + (back(v, d, k) === k + 1 ? 0 : 1);
        let y = x - k;
        while (x < n && y < m && a[x] === b[y]) [x, y] = [x + 1, y + 1];
        v[max + k] = x;
        if (x >= n && y >= m) {
          end = d;
          break;
        }
      }
    }
    const kept: [number, number][] = [];
    let [x, y] = [n, m];
    for (let d = end; d >= 0; d -= 1) {
      const k = x - y;
      const step = d === 0 ? 0 : back(trace[d] ?? v, d, k);
      const px = d === 0 ? 0 : (trace[d]?.[max + step] ?? 0);
      const py = px - step;
      while (x > px && y > py) {
        kept.push([x - 1, y - 1]);
        [x, y] = [x - 1, y - 1];
      }
      [x, y] = [px, py];
    }
    return kept.reverse();
  }

  static steps(this: void, path: Path): string[] {
    return path.flatMap((step) => ("key" in step ? [step.key] : []));
  }

  static apply(this: void, value: Value | undefined, cuts: readonly Cut[]): Value | undefined {
    let out = value;
    const texts = new Map<string, Extract<Cut, { kind: "text" }>[]>();
    for (const cut of cuts) {
      if (cut.kind === "presence") continue;
      if (cut.kind === "text") {
        const key = JSON.stringify(cut.path);
        const held = texts.get(key);
        if (held === undefined) texts.set(key, [cut]);
        else held.push(cut);
        continue;
      }
      out = Cuts.#at(out, cut.path, (held) => {
        switch (cut.kind) {
          case "key": {
            const fields = { ...object(held) };
            if (cut.value === undefined) delete fields[cut.key];
            else fields[cut.key] = cut.value;
            return fields;
          }
          case "member": {
            const members = Array.isArray(held) ? [...held] : [];
            const key = memberKey(cut.member);
            let at = 0;
            while (at < members.length && memberKey(members[at] ?? null) < key) at++;
            const there = at < members.length && memberKey(members[at] ?? null) === key;
            if (cut.present && !there) members.splice(at, 0, cut.member);
            else if (!cut.present && there) members.splice(at, 1);
            return members;
          }
          case "value":
            return cut.value;
          case "splice": {
            const items = Array.isArray(held) ? [...held] : [];
            items.splice(cut.at, cut.removed, ...cut.placed);
            return items;
          }
        }
      });
    }
    for (const group of texts.values()) {
      const path = group[0]?.path ?? [];
      out = Cuts.#at(out, path, (held) => Cuts.#text(held, group));
    }
    for (const cut of cuts)
      if (cut.kind !== "presence") continue;
      else if (cut.path.length === 0) out = Cuts.present(cut.field as Kind, out, cut.present);
      else if (out !== undefined)
        out = Cuts.#at(out, cut.path, (held) => Cuts.present(cut.field as Kind, held, cut.present));
    return out;
  }

  /** {@link Removed} */
  static present(this: void, kind: Kind, value: Value | undefined, present: boolean) {
    const empty = Schema.empty(kind);
    if (empty === undefined || !Same.value(kind, value, empty)) return value;
    return present ? (value ?? empty) : undefined;
  }

  static #at(
    value: Value | undefined,
    path: readonly (string | number)[],
    change: (held: Value | undefined) => Value | undefined,
  ): Value | undefined {
    const [step, ...rest] = path;
    if (step === undefined) return change(value);
    if (typeof step === "number") {
      const items = Array.isArray(value) ? [...value] : [];
      items[step] = Cuts.#at(items[step], rest, change) ?? null;
      return items;
    }
    const fields = { ...object(value) };
    const next = Cuts.#at(fields[step], rest, change);
    if (next === undefined) delete fields[step];
    else fields[step] = next;
    return fields;
  }

  static #text(held: Value | undefined, cuts: readonly Extract<Cut, { kind: "text" }>[]): Value {
    const rich = cuts[0]?.rich === true;
    const fields = rich ? object(held) : undefined;
    const body = rich ? fields?.text : held;
    const text = typeof body === "string" ? body : "";
    const ordered = [...cuts].sort((a, b) => a.offset - b.offset);
    const pieces: string[] = [];
    let [unit, scalar] = [0, 0];
    for (const cut of ordered) {
      const start = unit + Scalars.unit(text.slice(unit), cut.offset - scalar);
      if (cut.offset < scalar || !text.startsWith(cut.before, start))
        throw broken("a field's rendered value differs from its state");
      pieces.push(text.slice(unit, start), cut.after);
      unit = start + cut.before.length;
      scalar = cut.offset + cut.removed;
    }
    pieces.push(text.slice(unit));
    let marks = rich && Array.isArray(fields?.marks) ? [...fields.marks] : [];
    for (const cut of ordered.reverse()) {
      if (rich)
        marks = Cuts.#marks(
          marks,
          cut.offset,
          cut.removed,
          Scalars.count(cut.after),
          cut.marks ?? [],
        );
    }
    return rich ? { marks, text: pieces.join("") } : pieces.join("");
  }

  static #marks(
    marks: readonly Value[],
    offset: number,
    removed: number,
    added: number,
    fresh: readonly { from: number; to: number; key: string; value: unknown }[],
  ): Value[] {
    const end = offset + removed;
    const delta = added - removed;
    const out: { from: number; to: number; key: string; value: Value }[] = [];
    const add = (from: number, to: number, key: string, value: Value): void => {
      if (to <= from) return;
      const joined = out.find(
        (held) => held.key === key && held.to === from && Values.equal(held.value, value),
      );
      if (joined === undefined) out.push({ from, to, key, value });
      else joined.to = to;
    };
    const held = marks.flatMap((mark) => {
      const fields = Values.object(mark);
      return fields === undefined
        ? []
        : [
            {
              from: Number(fields.from),
              to: Number(fields.to),
              key: typeof fields.key === "string" ? fields.key : "",
              value: fields.value ?? null,
            },
          ];
    });
    const pieces = [
      ...held.flatMap(({ from, to, key, value }) => [
        ...(from < offset ? [{ from, to: Math.min(to, offset), key, value }] : []),
        ...(to > end ? [{ from: Math.max(from, end) + delta, to: to + delta, key, value }] : []),
      ]),
      ...fresh.map(({ from, to, key, value }) => ({
        from: from + offset,
        to: to + offset,
        key,
        value: value as Value,
      })),
    ].sort((a, b) => a.from - b.from || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
    for (const { from, to, key, value } of pieces) add(from, to, key, value);
    return out
      .sort((a, b) => a.from - b.from || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0))
      .map(({ from, key, to, value }) => ({ from, key, to, value }));
  }
}
