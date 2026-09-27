import { expect, test, vi } from "vitest";

import { Value } from "../../src/runtime/value";
import { Rows } from "../../src/storage/rows";
import { decodePage, decodeRow } from "../../src/storage/shape";
import { rowPage } from "../testkit/rows";

/** A page's rows decode once into the documents a read hands out; nothing walks them again. */

function issues(count: number): Record<string, unknown>[] {
  return Array.from({ length: count }, (_, at) => ({
    _id: `issues|${at.toString(16).padStart(32, "0")}`,
    _creationTime: 1_000 + at,
    Key: `LIN-${at}`,
    description: "a description long enough to leave the short-text path ".repeat(3),
    labels: at % 2 === 0 ? ["bug", { color: "red" }] : [],
    priority: at % 4,
    title: `issue ${at}`,
    ...(at % 3 === 0 ? {} : { assignee: `user ${at % 7}` }),
  }));
}

test("a row decodes to its document, fields in ascending name order beside its id", () => {
  const docs = issues(12);
  const page = decodePage(rowPage(docs));
  expect(page.docs).toEqual(docs);
  for (const doc of page.docs) {
    expect(Object.keys(doc)).toEqual(Object.keys(doc).sort());
    expect(Object.keys(doc)).toContain("_id");
  }
});

test("a decoded page is frozen throughout, and costs what freezing a copy of it estimates", () => {
  for (const count of [10, 100]) {
    const docs = issues(count);
    const page = decodePage(rowPage(docs, { versions: { a: 1 }, cursor: "c" }));
    expect(Object.isFrozen(page) && Object.isFrozen(page.docs)).toBe(true);
    for (const doc of page.docs) expect(Object.isFrozen(doc)).toBe(true);
    expect(Object.isFrozen(page.docs[0]?.labels)).toBe(true);
    const copy = { versions: { a: 1 }, cursor: "c", docs: Value.clone(docs) };
    expect(page.cost).toBe(Value.freeze(copy).bytes);
  }
});

test("a function returning decoded rows shares them rather than copying", () => {
  const page = decodePage(rowPage(issues(8)));
  const checked = Value.check({ page: page.docs });
  expect(Array.isArray(checked) || checked === null || typeof checked !== "object").toBe(false);
  const held = Value.plain(checked)?.page;
  expect(Array.isArray(held) && held.every((doc, at) => doc === page.docs[at])).toBe(true);
});

test("a page holding binary has no cost, so the cache walks it", () => {
  const page = decodePage(
    rowPage([{ _id: "blobs|1", _creationTime: 1, data: new Uint8Array([1, 2]).buffer }]),
  );
  expect(page.cost).toBeUndefined();
  expect(page.docs[0]?.data).toBeInstanceOf(ArrayBuffer);
});

test("a row holding none of its shape's fields decodes to its id and creation time", () => {
  const page = decodePage(
    rowPage([
      { _id: "issues|1", _creationTime: 5 },
      { _id: "issues|2", _creationTime: 6, title: "b" },
    ]),
  );
  expect(page.docs[0]).toEqual({ _id: "issues|1", _creationTime: 5 });
});

test("a row that is not its shape's canonical encoding is refused", () => {
  const { shape, rows } = rowPage([{ _id: "issues|1", _creationTime: 1, title: "a" }]);
  const unused = rows.slice();
  // The row's bitmap sits after the id, the creation time and the row's length.
  const bitmap = 1 + "issues|1".length + 8 + 1;
  unused[bitmap] |= 0x80;
  expect(() => Rows.decode(shape, unused)).toThrow("presence bitmap");
  const short = rows.slice(0, rows.length - 1);
  expect(() => Rows.decode(shape, short)).toThrow();
});

test("a point read's row decodes to the same frozen document a page holds", () => {
  const [doc] = issues(1);
  const { shape, rows } = rowPage([doc!]);
  const read = decodeRow({ shape, row: rows });
  expect(read).toEqual(doc);
  expect(Object.isFrozen(read)).toBe(true);
  expect(decodeRow(null)).toBeUndefined();
  expect(() => Value.check({ doc: read })).not.toThrow();
});

test("a function result check walks no field of a decoded row, and still bounds its depth", () => {
  const page = decodePage(rowPage(issues(50)));
  const walked = vi.spyOn(String.prototype, "isWellFormed");
  try {
    Value.check({ page: page.docs, isDone: true });
    expect(walked).not.toHaveBeenCalled();
  } finally {
    walked.mockRestore();
  }
  // Each document holds an array of an object, two levels below it.
  let nested: unknown = page.docs[0];
  for (let level = 0; level < 14; level++) nested = [nested];
  expect(() => Value.check(nested)).not.toThrow();
  expect(() => Value.check([nested])).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
});

test("a copy of a decoded row is checked as any other value", () => {
  const [doc] = decodePage(rowPage(issues(1))).docs;
  expect(() => Value.check({ ...doc, title: "\ud800" })).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
  expect(() => Value.check({ ...doc, $bad: 1 })).toThrow(
    expect.objectContaining({ code: "EMBEDDED_INVALID_ARGUMENT" }),
  );
});

test("the read cache sizes a point read's row without walking it, at 10 and 100 fields", () => {
  for (const width of [10, 100]) {
    const [issue] = issues(1);
    const doc = {
      ...issue!,
      ...Object.fromEntries(Array.from({ length: width }, (_, at) => [`f${at}`, { at }])),
    };
    const { shape, rows } = rowPage([doc]);
    const read = decodeRow({ shape, row: rows });
    const walked = vi.spyOn(Object, "entries");
    let bytes: number;
    try {
      bytes = Value.freeze(read).bytes;
      expect(walked).not.toHaveBeenCalled();
    } finally {
      walked.mockRestore();
    }
    expect(bytes).toBe(Value.freeze(Value.clone(doc)).bytes);
  }
});

test("a row's strings and numbers read the same on the field fast path as off it", () => {
  const docs = [
    {
      _id: "t|1",
      _creationTime: 1,
      a: "",
      b: "twelve chars",
      c: "thirteen char",
      d: "é",
      e: "x".repeat(127),
      f: "y".repeat(128),
      g: "ü".repeat(40),
      h: Number.NaN,
      i: -0,
      j: Number.POSITIVE_INFINITY,
      k: 1.5,
      l: null,
      m: 7n,
    },
  ];
  const [doc] = decodePage(rowPage(docs)).docs;
  expect(doc).toEqual(docs[0]);
  expect(Object.is(doc?.i, -0)).toBe(true);
});

test("a document whose field sorts before the system fields keeps ascending name order", () => {
  const docs = [{ _id: "t|1", _creationTime: 1, Alpha: 1, beta: "b" }];
  const [doc] = decodePage(rowPage(docs)).docs;
  expect(Object.keys(doc ?? {})).toEqual(["Alpha", "_creationTime", "_id", "beta"]);
});
