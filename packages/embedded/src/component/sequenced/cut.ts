import { Rows } from "../../lib/rows";
import { type Infer, v, type Value } from "convex/values";

import { compare } from "../../lib/compare";
import { hostedError } from "../../lib/error";
import { decodeKind } from "../chunked/kind";
import { keyText } from "../../sequence/key";
import type { Path } from "../../sequence/op";
import { type Kind, emptyValue } from "../../sequence/schema";
import { equalValues, valueObject } from "../../sequence/values";
import { Kept } from "./kept";
import { sameValue } from "./same";
import type {
  Adopted,
  Keyed,
  Removed,
  Rendered,
  Spliced,
} from "../../../../../docs/spec/fields/log.yaml";
import { scalars } from "../../sequence/text/delta";

const stepValidator = () => v.union(v.string(), v.number());

const stretchValidator = () =>
  v.object({
    from: v.number(),
    to: v.number(),
    key: v.string(),
    value: v.any(),
  });

export const cutValidator = () =>
  v.union(
    v.object({
      kind: v.literal("text"),
      path: v.array(stepValidator()),
      rich: v.boolean(),
      offset: v.number(),
      unit: v.number(),
      before: v.string(),
      after: v.string(),
      marks: v.optional(v.array(stretchValidator())),
      removed: v.number(),
    }),
    v.object({
      kind: v.literal("key"),
      path: v.array(stepValidator()),
      key: v.string(),
      value: v.optional(v.any()),
    }),
    v.object({
      kind: v.literal("member"),
      path: v.array(stepValidator()),
      member: v.any(),
      present: v.boolean(),
    }),
    v.object({
      kind: v.literal("value"),
      path: v.array(stepValidator()),
      value: v.optional(v.any()),
    }),
    v.object({
      kind: v.literal("splice"),
      path: v.array(stepValidator()),
      at: v.number(),
      removed: v.number(),
      placed: v.array(v.any()),
    }),
    v.object({
      kind: v.literal("presence"),
      path: v.array(stepValidator()),
      present: v.boolean(),
      field: v.any(),
    }),
  );
export type Cut = Infer<ReturnType<typeof cutValidator>>;

const broken = (what: string) => hostedError("EMBEDDED_INVARIANT", what);

const object = (value: Value | undefined): Record<string, Value | undefined> =>
  valueObject(value ?? {}) ?? {};

const memberKey = (value: Value): string => keyText(value);

const own = (item: Value | undefined): string => {
  const fields = valueObject(item ?? null);
  return fields === undefined ? keyText(["plain", item ?? null]) : keyText(["object", fields]);
};

/** {@link Spliced} */
export function splicedCuts(
  path: readonly (string | number)[],
  before: Value | undefined,
  after: Value | undefined,
): Cut[] {
  const from = Array.isArray(before) ? before : [];
  const to = Array.isArray(after) ? after : [];
  const kept = new Kept(from.map(own), to.map(own)).pairs;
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
  return hunks.reverse();
}

/** {@link Adopted} */
export function strayCuts(
  kind: Kind,
  raw: Value | undefined,
  rendered: Value | undefined,
  path: readonly string[] = [],
): Cut[] {
  switch (kind.kind) {
    case "map":
      return kind.fields.flatMap(([key, inner]) =>
        strayCuts(inner, object(raw)[key], object(rendered)[key], [...path, key]),
      );
    case "list":
    case "tree":
    case "set":
      return !Array.isArray(raw) || stands(raw, rendered ?? [])
        ? []
        : splicedCuts(path, raw, rendered);
    default:
      return [];
  }
}

function stands(raw: Value | undefined, rendered: Value | undefined): boolean {
  if (Array.isArray(raw))
    return (
      Array.isArray(rendered) &&
      raw.length === rendered.length &&
      raw.every((item, at) => stands(item, rendered[at]))
    );
  const before = valueObject(raw ?? null);
  const after = valueObject(rendered ?? null);
  if (before === undefined || after === undefined)
    return equalValues(raw ?? null, rendered ?? null);
  return [...new Set([...Object.keys(before), ...Object.keys(after)])].every(
    (key) => (key === "_id" && before[key] === undefined) || stands(before[key], after[key]),
  );
}

export function pathSteps(path: Path): string[] {
  return path.flatMap((step) => ("key" in step ? [step.key] : []));
}

/** {@link Rendered} */
export function applyCuts(value: Value | undefined, cuts: readonly Cut[]): Value | undefined {
  let out = value;
  const texts = new Map<string, Extract<Cut, { kind: "text" }>[]>();
  for (let at = 0; at < cuts.length; at += 1) {
    const cut = cuts[at];
    if (cut === undefined || cut.kind === "presence") continue;
    if (cut.kind === "member") {
      const run = memberRun(cuts, at, JSON.stringify(cut.path));
      out = atPath(out, cut.path, (held) => cutMembers(held, run));
      at += run.length - 1;
      continue;
    }
    if (cut.kind === "text") {
      const key = JSON.stringify(cut.path);
      const held = texts.get(key);
      if (held === undefined) texts.set(key, [cut]);
      else held.push(cut);
      continue;
    }
    out = atPath(out, cut.path, (held) => {
      switch (cut.kind) {
        case "key": {
          const fields = { ...object(held) };
          if (cut.value === undefined) delete fields[cut.key];
          else fields[cut.key] = cut.value;
          return fields;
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
    out = atPath(out, path, (held) => cutText(held, group));
  }
  for (const cut of cuts) {
    if (cut.kind !== "presence") continue;
    const kind = decodeKind(cut.field);
    if (kind === undefined) throw broken("a presence cut names no kind");
    if (cut.path.length === 0) out = presentValue(kind, out, cut.present);
    else if (out !== undefined)
      out = atPath(out, cut.path, (held) => presentValue(kind, held, cut.present));
  }
  return out;
}

/** {@link Removed} */
export function presentValue(kind: Kind, value: Value | undefined, present: boolean) {
  const empty = emptyValue(kind);
  if (empty === undefined || !sameValue(kind, value, empty)) return value;
  return present ? (value ?? empty) : undefined;
}

function atPath(
  value: Value | undefined,
  path: readonly (string | number)[],
  change: (held: Value | undefined) => Value | undefined,
): Value | undefined {
  const [step, ...rest] = path;
  if (step === undefined) return change(value);
  if (typeof step === "number") {
    const items = Array.isArray(value) ? [...value] : [];
    items[step] = atPath(items[step], rest, change) ?? null;
    return items;
  }
  const fields = { ...object(value) };
  const next = atPath(fields[step], rest, change);
  if (next === undefined) delete fields[step];
  else fields[step] = next;
  return fields;
}

type MemberCut = Extract<Cut, { kind: "member" }>;

function memberRun(cuts: readonly Cut[], from: number, path: string): MemberCut[] {
  const run: MemberCut[] = [];
  for (let at = from; at < cuts.length; at += 1) {
    const cut = cuts[at];
    if (cut?.kind !== "member" || JSON.stringify(cut.path) !== path) break;
    run.push(cut);
  }
  return run;
}

/** {@link Keyed} */
function cutMembers(held: Value | undefined, cuts: readonly MemberCut[]): Value[] {
  const members = new Map(
    (Array.isArray(held) ? held : []).map((member) => [memberKey(member), member]),
  );
  for (const { member, present } of cuts) {
    const key = memberKey(member);
    if (!present) members.delete(key);
    else if (!members.has(key)) members.set(key, member);
  }
  return [...members].sort(([a], [b]) => compare(a, b)).map(([, member]) => member);
}

function cutText(held: Value | undefined, cuts: readonly Extract<Cut, { kind: "text" }>[]): Value {
  const rich = cuts[0]?.rich === true;
  const fields = rich ? object(held) : undefined;
  const body = rich ? fields?.text : held;
  const text = typeof body === "string" ? body : "";
  const ordered = [...cuts].sort((a, b) => a.offset - b.offset);
  const pieces: string[] = [];
  let unit = 0;
  for (const cut of ordered) {
    if (cut.unit < unit || !text.startsWith(cut.before, cut.unit))
      throw broken("a field's rendered value differs from its state");
    pieces.push(text.slice(unit, cut.unit), cut.after);
    unit = cut.unit + cut.before.length;
  }
  pieces.push(text.slice(unit));
  let marks = rich && Array.isArray(fields?.marks) ? [...fields.marks] : [];
  for (const cut of ordered.reverse()) {
    if (rich) marks = cutMarks(marks, cut.offset, cut.removed, scalars(cut.after), cut.marks ?? []);
  }
  return rich ? { marks, text: pieces.join("") } : pieces.join("");
}

function cutMarks(
  marks: readonly Value[],
  offset: number,
  removed: number,
  added: number,
  fresh: readonly { from: number; to: number; key: string; value: Value }[],
): Value[] {
  const end = offset + removed;
  const delta = added - removed;
  const out: { from: number; to: number; key: string; value: Value }[] = [];
  const open = new Rows<(typeof out)[number][]>();
  const add = (from: number, to: number, key: string, value: Value): void => {
    if (to <= from) return;
    const ending = open.get(key, String(from));
    const joined = ending?.find((held) => equalValues(held.value, value));
    if (joined === undefined) {
      const stretch = { from, to, key, value };
      out.push(stretch);
      open.group(key, String(to), stretch);
      return;
    }
    ending?.splice(ending.indexOf(joined), 1);
    joined.to = to;
    open.group(key, String(to), joined);
  };
  const held = marks.flatMap((mark) => {
    const fields = valueObject(mark);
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
      value,
    })),
  ].sort((a, b) => a.from - b.from || compare(a.key, b.key));
  for (const { from, to, key, value } of pieces) add(from, to, key, value);
  return out
    .sort((a, b) => a.from - b.from || compare(a.key, b.key))
    .map(({ from, key, to, value }) => ({ from, key, to, value }));
}
