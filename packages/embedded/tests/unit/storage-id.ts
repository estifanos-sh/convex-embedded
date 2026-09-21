import { describe, expect, test } from "vitest";

import { StorageIds } from "../../src/storage/id";

describe("storage-id-path id extraction", () => {
  test("skips a missing or cleared optional field", () => {
    const compiled = StorageIds.decode(["image"]);
    expect(compiled.read({})).toEqual([]);
    expect(compiled.read({ image: null })).toEqual([]);
  });

  test("reads each element of an array ref with multiplicity", () => {
    const compiled = StorageIds.decode(["attachments[]"]);
    expect(compiled.read({ attachments: ["s1", "s2", "s1"] })).toEqual(["s1", "s2", "s1"]);
  });

  test("descends into a nested object ref", () => {
    const compiled = StorageIds.decode(["cover.hero"]);
    expect(compiled.read({ cover: { hero: "s9" } })).toEqual(["s9"]);
    expect(compiled.read({ cover: {} })).toEqual([]);
    expect(compiled.read({})).toEqual([]);
  });

  test("treats escaped separators and collection markers as literal field names", () => {
    const compiled = StorageIds.decode([
      "a\\.b",
      "literal\\[\\]",
      "literal\\{\\}",
      "nested.actual\\.field",
    ]);
    expect(
      compiled.read({
        "a.b": "dot",
        "literal[]": "array-name",
        "literal{}": "record-name",
        nested: { "actual.field": "nested-dot" },
      }),
    ).toEqual(["dot", "array-name", "record-name", "nested-dot"]);
  });

  test("composes array-of-object refs", () => {
    const compiled = StorageIds.decode(["gallery[].hero"]);
    expect(compiled.read({ gallery: [{ hero: "a" }, { hero: "b" }, {}] })).toEqual(["a", "b"]);
  });

  test("composes record refs", () => {
    const compiled = StorageIds.decode(["attachments{}", "nested{}.image"]);
    expect(
      compiled.read({
        attachments: { cover: "a", ignored: 1 },
        nested: { first: { image: "b" }, second: {} },
      }),
    ).toEqual(["a", "b"]);
  });

  test("reads across multiple storage-id paths", () => {
    const compiled = StorageIds.decode(["image", "attachments[]"]);
    expect(compiled.read({ image: "s1", attachments: ["s2"] })).toEqual(["s1", "s2"]);
  });

  test("a null row yields no ids", () => {
    const compiled = StorageIds.decode(["image"]);
    expect(compiled.read(null)).toEqual([]);
  });
});

describe("storage-id-path before/after diff", () => {
  test("field overwrite dereferences old and references new", () => {
    const compiled = StorageIds.decode(["image"]);
    const diff = StorageIds.diff(compiled.read({ image: "old" }), compiled.read({ image: "new" }));
    expect(diff.dereferenced).toEqual(["old"]);
    expect(diff.newlyReferenced).toEqual(["new"]);
  });

  test("same id both sides is a no-op", () => {
    const compiled = StorageIds.decode(["image"]);
    const diff = StorageIds.diff(compiled.read({ image: "s1" }), compiled.read({ image: "s1" }));
    expect(diff.dereferenced).toEqual([]);
    expect(diff.newlyReferenced).toEqual([]);
  });

  test("row delete dereferences every prior id", () => {
    const compiled = StorageIds.decode(["image", "attachments[]"]);
    const diff = StorageIds.diff(
      compiled.read({ image: "s1", attachments: ["s2", "s3"] }),
      compiled.read(null),
    );
    expect(diff.dereferenced.sort()).toEqual(["s1", "s2", "s3"]);
    expect(diff.newlyReferenced).toEqual([]);
  });

  test("array element removal dereferences only the removed element", () => {
    const compiled = StorageIds.decode(["attachments[]"]);
    const diff = StorageIds.diff(
      compiled.read({ attachments: ["s1", "s2"] }),
      compiled.read({ attachments: ["s1"] }),
    );
    expect(diff.dereferenced).toEqual(["s2"]);
    expect(diff.newlyReferenced).toEqual([]);
  });

  test("duplicate ids keep multiplicity: removing one leaves one referenced", () => {
    const compiled = StorageIds.decode(["attachments[]"]);
    const diff = StorageIds.diff(
      compiled.read({ attachments: ["s1", "s1"] }),
      compiled.read({ attachments: ["s1"] }),
    );
    expect(diff.dereferenced).toEqual(["s1"]);
    expect(diff.newlyReferenced).toEqual([]);
  });

  test("array insert references only the added element", () => {
    const compiled = StorageIds.decode(["attachments[]"]);
    const diff = StorageIds.diff(
      compiled.read({ attachments: ["s1"] }),
      compiled.read({ attachments: ["s1", "s2"] }),
    );
    expect(diff.dereferenced).toEqual([]);
    expect(diff.newlyReferenced).toEqual(["s2"]);
  });

  test("empty compiled paths short-circuit to no ids", () => {
    const compiled = StorageIds.decode([]);
    expect(compiled.read({ image: "s1" })).toEqual([]);
  });
});
