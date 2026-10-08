import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { Patch } from "../../src/browser/patch";
import type { WatchEdit } from "../../src/browser/protocol";
import { Value } from "../../src/runtime/value";
import { settings } from "../testkit/merge/history";

/** A drawn Convex value: scalars, strings, rows and arrays of them, a few levels deep. */
function value(tc: hegel.TestCase, depth: number): unknown {
  const kind = tc.draw(gs.integers({ minValue: 0, maxValue: depth > 0 ? 5 : 3 }));
  switch (kind) {
    case 0:
      return tc.draw(gs.integers({ minValue: -3, maxValue: 3 }));
    case 1:
      return tc.draw(gs.text({ maxSize: 6 }));
    case 2:
      return tc.draw(gs.booleans());
    case 3:
      return null;
    case 4:
      return Array.from({ length: tc.draw(gs.integers({ minValue: 0, maxValue: 4 })) }, () =>
        value(tc, depth - 1),
      );
    default: {
      const out: Record<string, unknown> = {};
      for (const key of ["_id", "a", "b", "body"])
        if (tc.draw(gs.booleans())) out[key] = value(tc, depth - 1);
      return out;
    }
  }
}

/** `previous` with drawn edits: a value replaced, a key added or dropped, an array or string cut. */
function edited(tc: hegel.TestCase, previous: unknown, depth: number): unknown {
  if (tc.draw(gs.integers({ minValue: 0, maxValue: 3 })) === 0) return value(tc, depth);
  if (typeof previous === "string") {
    const at = tc.draw(gs.integers({ minValue: 0, maxValue: previous.length }));
    const cut = tc.draw(gs.integers({ minValue: 0, maxValue: previous.length - at }));
    return previous.slice(0, at) + tc.draw(gs.text({ maxSize: 3 })) + previous.slice(at + cut);
  }
  if (Array.isArray(previous)) {
    const next = previous.map((item) =>
      tc.draw(gs.booleans()) ? edited(tc, item, depth - 1) : item,
    );
    if (tc.draw(gs.booleans())) {
      const at = tc.draw(gs.integers({ minValue: 0, maxValue: next.length }));
      next.splice(at, tc.draw(gs.integers({ minValue: 0, maxValue: 2 })), value(tc, depth - 1));
    }
    return next;
  }
  const fields = Value.plain(previous);
  if (fields === undefined) return value(tc, depth);
  const next: Record<string, unknown> = {};
  for (const [key, item] of Object.entries(fields)) {
    const step = tc.draw(gs.integers({ minValue: 0, maxValue: 2 }));
    if (step === 1) next[key] = edited(tc, item, depth - 1);
    else if (step === 0) next[key] = item;
  }
  if (tc.draw(gs.booleans()))
    next[tc.draw(gs.sampledFrom(["a", "c", "body"]))] = value(tc, depth - 1);
  return next;
}

/** The value at `path` in `value`, or `undefined` past its end. */
function at(value: unknown, path: ReadonlyArray<string | number>): unknown {
  let node = value;
  for (const key of path)
    node = node === null || typeof node !== "object" ? undefined : Reflect.get(node, key);
  return node;
}

/** How many leading items, then trailing ones, two sequences share, the trailing past the leading. */
function shared(before: ArrayLike<unknown>, after: ArrayLike<unknown>): [number, number] {
  const same = (left: unknown, right: unknown) =>
    typeof left === "string" ? left === right : Value.equal(left, right);
  let head = 0;
  while (head < before.length && head < after.length && same(before[head], after[head])) head += 1;
  let tail = 0;
  while (
    tail < before.length - head &&
    tail < after.length - head &&
    same(before[before.length - 1 - tail], after[after.length - 1 - tail])
  )
    tail += 1;
  return [head, tail];
}

/** Every container no edit's path passes through is the previous one itself. */
function sharing(
  previous: unknown,
  applied: unknown,
  edits: WatchEdit[],
  path: Array<string | number>,
): void {
  if (previous === null || typeof previous !== "object") return;
  const prefix = (left: ReadonlyArray<unknown>, right: ReadonlyArray<unknown>) =>
    left.length <= right.length && left.every((key, index) => right[index] === key);
  if (edits.some((edit) => prefix(edit.path, path))) return;
  if (!edits.some((edit) => prefix(path, edit.path))) {
    expect(applied).toBe(previous);
    return;
  }
  for (const key of Object.keys(previous)) {
    const step = Array.isArray(previous) ? Number(key) : key;
    sharing(Reflect.get(previous, key), at(applied, [step]), edits, [...path, step]);
  }
}

/**
 * Law: a watch patch turns the value a subscriber last received into the new answer exactly; it
 * names only what changed, each edit a change and each cut the window between the common prefix
 * and suffix; every container no edit reaches is handed on as it was, so an unchanged row keeps
 * its identity; the previous value is never written; and a first answer, or a root of another
 * kind, crosses whole.
 */
test("a patch applied to the last answer is the next answer, naming and copying only what changed", async () => {
  await hegel.testAsync(async (tc) => {
    const previous = value(tc, 3);
    const next = edited(tc, structuredClone(previous), 3);
    expect(Patch.between(undefined, next)).toBeUndefined();
    const patch = Patch.between(previous, structuredClone(next));
    const whole =
      !(Array.isArray(previous) && Array.isArray(next)) &&
      !(typeof previous === "string" && typeof next === "string") &&
      !(Value.plain(previous) !== undefined && Value.plain(next) !== undefined) &&
      !Value.equal(previous, next);
    expect(patch === undefined).toBe(whole);
    if (patch === undefined) return;
    if (Value.equal(previous, next)) expect(patch.edits).toEqual([]);
    for (const edit of patch.edits) {
      const before = at(previous, edit.path);
      const after = at(next, edit.path);
      if ("insert" in edit) {
        expect(typeof before === "string" || Array.isArray(before)).toBe(true);
        if (typeof before !== "string" && !Array.isArray(before)) continue;
        if (typeof after !== "string" && !Array.isArray(after))
          return expect.unreachable("a sequence");
        const [head, tail] = shared(before, after);
        expect([edit.at, edit.cut]).toEqual([head, before.length - head - tail]);
        expect(edit.insert.length).toBe(after.length - head - tail);
        expect(edit.cut + edit.insert.length).toBeGreaterThan(0);
      } else if ("remove" in edit) {
        expect(at(previous, edit.path.slice(0, -1))).toHaveProperty([String(edit.path.at(-1))]);
      } else {
        expect(Value.equal(before, after) && before !== undefined).toBe(false);
      }
    }
    const frozen = structuredClone(previous);
    const deep = (node: unknown): void => {
      if (node === null || typeof node !== "object") return;
      Object.freeze(node);
      for (const child of Object.values(node)) deep(child);
    };
    deep(frozen);
    const applied = Patch.apply(frozen, structuredClone(patch));
    expect(applied).toEqual(next);
    expect(Value.equal(applied, next)).toBe(true);
    sharing(frozen, applied, patch.edits, []);
  }, settings(400));
});

test("a patch that cannot apply to the cached answer is refused", () => {
  expect(() => Patch.apply("text", { edits: [{ path: ["a"], value: 1 }] })).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVARIANT" }),
  );
  expect(() =>
    Patch.apply({ a: 1 }, { edits: [{ at: 0, cut: 0, insert: "x", path: ["a"] }] }),
  ).toThrow(expect.objectContaining({ code: "EMBEDDED_INVARIANT" }));
  expect(() => Patch.apply([1], { edits: [{ at: 0, cut: 0, insert: "x", path: [] }] })).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVARIANT" }),
  );
  expect(() => Patch.apply({ a: 1 }, { edits: [{ path: [], value: 1 }] })).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVARIANT" }),
  );
});
