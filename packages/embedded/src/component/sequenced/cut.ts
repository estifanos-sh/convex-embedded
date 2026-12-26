import { type Infer, v, type Value } from "convex/values";

import { keyText } from "../../sequence/key";
import { type Kind } from "../../sequence/schema";
import { equalValues, valueObject } from "../../sequence/values";
import { Kept } from "./kept";
import type { Adopted, Spliced } from "../../../../../docs/spec/fields/log.yaml";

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

const object = (value: Value | undefined): Record<string, Value | undefined> =>
  valueObject(value ?? {}) ?? {};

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
