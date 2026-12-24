import { LIMITS } from "../../src/lib/limits";

type Row = Record<string, unknown>;
type Shape = (rows: readonly Row[]) => unknown;

const [HIGHEST, TOO_BIG] = [2n ** 63n - 1n, 2n ** 63n];

const nested = (levels: number, value: unknown): unknown =>
  levels === 0 ? value : [nested(levels - 1, value)];

/** Reads `value` each time it runs, one more than the time before. */
const counting = (): (() => number) => {
  let reads = 0;
  return () => (reads += 1);
};

const defined = (row: Row, key: string, get: () => unknown, enumerable = true): Row =>
  Object.defineProperty(row, key, { get, enumerable, configurable: true });

const page = (rows: readonly unknown[], beside: Row = {}): Row => ({
  page: rows,
  isDone: true,
  ...beside,
});

const wide = (fields: number): Row =>
  Object.fromEntries(Array.from({ length: fields }, (_, at) => [`f${at}`, at]));

/** The page `rows` returned as each its handler could, all of one answer: its text is `itself`'s. */
export const SAME: Readonly<Record<string, Shape>> = {
  itself: (rows) => page(rows),
  spread: (rows) => page(rows.map((row) => ({ ...row }))),
  reversed: (rows) => page(rows.map((row) => Object.fromEntries(Object.entries(row).reverse()))),
  cloned: (rows) => page(structuredClone(rows)),
  read: (rows) => {
    JSON.stringify(rows);
    return page(rows);
  },
  halved: (rows) => page(rows.map((row, at) => (at % 2 === 0 ? row : { ...row }))),
  restored: (rows) => {
    for (const row of rows) row["n"] = Number(row["n"]);
    return page(rows);
  },
  unordered: (rows) => ({ isDone: true, page: rows }),
  absent: (rows) => page(rows, { gone: undefined }),
};

/** Results the answer carries as Convex would serialize them, whatever their rows' shapes. */
export const VALUES: Readonly<Record<string, Shape>> = {
  ...SAME,
  list: (rows) => rows,
  one: (rows) => rows[0] ?? null,
  none: () => null,
  apart: (rows) => ({ first: rows[0], rest: { of: rows.slice(1) }, page: [] }),
  repeated: (rows) => page([...rows, ...rows, ...rows.map((row) => ({ ...row }))]),
  turned: (rows) => page([...rows].reverse()),
  fewer: (rows) => page(rows.slice(1)),
  edited: (rows) => {
    for (const row of rows) row["n"] = Number(row["n"]) + 1;
    return page(rows);
  },
  written: (rows) => {
    for (const row of rows) row["body"] = "written";
    return page(rows);
  },
  inside: (rows) => {
    for (const row of rows) Reflect.set(Object(row["meta"]), "m", "inside");
    return page(rows);
  },
  removed: (rows) => {
    for (const row of rows) Reflect.deleteProperty(row, "n");
    return page(rows);
  },
  unbodied: (rows) => {
    for (const row of rows) Reflect.deleteProperty(row, "body");
    return page(rows);
  },
  added: (rows) => page(rows.map((row) => Object.assign(row, { extra: { of: [1, HIGHEST] } }))),
  beside: (rows) => page(rows.map((row) => ({ ...row, twin: row }))),
  hidden: (rows) => page(rows.map((row) => defined(row, "n", () => 0, false))),
  projected: (rows) => page(rows.map(({ _id, n }) => ({ _id, n }))),
  mixed: (rows) => page(rows.map((row, at) => (at % 2 === 0 ? row : { _id: row["_id"], n: 9 }))),
  frozen: (rows) => page(rows.map((row) => Object.freeze(row))),
  symbols: (rows) => page(rows.map((row) => Object.assign(row, { [Symbol("oracle")]: 1 }))),
  numbers: (rows) =>
    page(rows, { of: [-0, NaN, Infinity, 1e300, HIGHEST, new Uint8Array([1, 2]).buffer, "ü\n"] }),
  // Each getter runs once, as Convex's own serializing walk runs it.
  counted: (rows) => {
    const [reads, own] = [counting(), counting()];
    const [first, ...rest] = rows;
    const held = defined({ isDone: true, rest }, "page", () => (reads(), [first]));
    return defined(held, "reads", () => reads() + 10 * own());
  },
  sibling: (rows) => page([...rows, defined({}, "of", counting())]),
  owned: (rows) => page(rows.map((row) => defined(row, "z", counting()))),
  // A getter's write shows in what the walk reads after it, never in what it read before.
  moved: (rows) => {
    const [first, second] = rows;
    if (first !== undefined && second !== undefined)
      defined(first, "z", () => {
        second["n"] = 99;
        first["key"] = "late";
        return 1;
      });
    return page(rows);
  },
};

/** Results Convex refuses, each beside rows returned untouched: what it says, whichever is first. */
export const REFUSED: Readonly<Record<string, Shape>> = {
  undefined: (rows) => page([...rows, undefined]),
  function: (rows) => page(rows, { act: () => 1 }),
  symbol: (rows) => page(rows, { act: Symbol("oracle") }),
  instance: (rows) => page([...rows, new Map()]),
  dollar: (rows) => page(rows, { $act: 1 }),
  accented: (rows) => page(rows, { é: 1 }),
  long: (rows) => page(rows, { ["f".repeat(LIMITS.fieldNameLength + 1)]: 1 }),
  integer: (rows) => page(rows, { of: TOO_BIG }),
  within: (rows) => page(rows.map((row) => Object.assign(row, { $act: 1 }))),
  items: (rows) => page(rows, { of: Array.from({ length: LIMITS.arrayItems + 1 }, () => 0) }),
  fields: (rows) => page(rows, { of: wide(LIMITS.objectFields + 1) }),
  large: (rows) => page(rows, { of: "x".repeat(LIMITS.functionResultBytes) }),
  "large and undefined": (rows) =>
    page([...rows, undefined], { of: "x".repeat(LIMITS.functionResultBytes) }),
  "items then nested": (rows) =>
    page(rows, {
      a: Array.from({ length: LIMITS.arrayItems + 1 }, () => 0),
      b: nested(LIMITS.valueNesting + 1, 0),
    }),
  "nested then items": (rows) =>
    page(rows, {
      a: nested(LIMITS.valueNesting + 1, 0),
      b: Array.from({ length: LIMITS.arrayItems + 1 }, () => 0),
    }),
};

/** A page `levels` lists down: a row's own fields nest past the limit before the page does. */
export const DEEP: Readonly<Record<string, Shape>> = Object.fromEntries(
  [6, 5, 4, 3, 2, 1, 0].flatMap((short) => [
    [`deep ${short}`, (rows: readonly Row[]) => nested(LIMITS.valueNesting - short, rows[0])],
    [`deep ${short} spread`, (rows) => nested(LIMITS.valueNesting - short, { ...rows[0] })],
  ]),
);

export const WALKED: Readonly<Record<string, Shape>> = { ...VALUES, ...REFUSED, ...DEEP };

/** The result an answer names: its skeleton, each row it places put back whole where it stood. */
export function placed(answer: Record<string, unknown>): unknown {
  const listed = (value: unknown): Row[] =>
    Array.isArray(value) ? value.map((each) => Object(each)) : [];
  const changes = listed(answer["changes"]);
  const bodies = new Map(
    changes.map(({ rowId, fields }) => [String(rowId), { ...Object(fields), _id: rowId }]),
  );
  const root = { "": structuredClone(answer["result"]) };
  const base = Array.isArray(answer["result"]) ? "" : "/page";
  const count = answer["resultRows"] === undefined ? changes.length : answer["resultItems"];
  const keys = answer["resultKeys"];
  const rows = [
    ...changes
      .slice(0, Number(count ?? 0))
      .map(({ rowId }, at): Row => ({ path: `${base}/${at}`, rowId, keys })),
    ...listed(answer["resultRows"]),
  ];
  for (const { path, rowId, keys: named } of rows) {
    const names = String(path)
      .split("/")
      .map((name) => name.replaceAll("~1", "/").replaceAll("~0", "~"));
    const last = names.pop() ?? "";
    let at: Row = root;
    for (const name of names) at = Object(at[name]);
    const body = Object.entries(bodies.get(String(rowId)) ?? {});
    const kept = Array.isArray(named) ? body.filter(([key]) => named.includes(key)) : body;
    at[last] = { ...Object.fromEntries(kept), ...Object(at[last] ?? {}) };
  }
  return root[""];
}
