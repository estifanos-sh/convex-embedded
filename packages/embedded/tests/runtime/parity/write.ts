import { afterEach, beforeEach, describe, expect, test } from "vitest";

import { Parity, at, ids } from "../../testkit/parity";

let parity: Parity;
let seeded: { hosted: string[]; embedded: string[] };
let tag: { hosted: string[]; embedded: string[] };

// Every test gets its own seeded pair: the project shuffles test order, and a sibling's writes would
// otherwise leak into each expectation.
beforeEach(async () => {
  parity = await Parity.open("parity_write");
  seeded = ids(
    await parity.step("mutation", "seed", {
      docs: [
        { kind: "a", rank: 1, tag: "x", nested: { a: 1, b: "one" } },
        { kind: "a", rank: 2 },
      ],
    }),
  );
  tag = ids(await parity.step("mutation", "insertTag", { name: "t" }));
});

afterEach(() => parity.close());

async function same(
  kind: "query" | "mutation",
  name: string,
  args: Parameters<Parity["step"]>[2],
): Promise<[unknown, unknown]> {
  const shapes = parity.shapes(await parity.step(kind, name, args));
  expect(shapes[1]).toEqual(shapes[0]);
  return shapes;
}

describe("db write parity", () => {
  test("insert returns the new id and get reads it back", async () => {
    const [h, e] = await parity.step("mutation", "insert", { doc: { kind: "n", rank: 0 } });
    expect(typeof Reflect.get(Object(h), "ok")).toBe("string");
    expect(typeof Reflect.get(Object(e), "ok")).toBe("string");
    const inserted = ids([h, e]);
    const [got] = await same("query", "get", at(inserted, 0, "id"));
    expect(got).toMatchObject({ ok: { kind: "n", rank: 0 } });
  });

  test("patch with undefined removes the field, a missing key leaves it, null stores null", async () => {
    const [got] = await same(
      "mutation",
      "patch",
      at(seeded, 0, "id", { partial: { rank: 5 }, unset: ["tag"] }),
    );
    expect(got).toEqual({
      ok: { _id: "#0", _creationTime: "@0", kind: "a", rank: 5, nested: { a: 1, b: "one" } },
    });
    await same("mutation", "patch", at(seeded, 0, "id", { partial: { tag: null } }));
    await same("mutation", "patch", at(seeded, 0, "id", { partial: { nested: { a: 2 } } }));
    await same("mutation", "patch", at(seeded, 0, "id", { partial: {} }));
  });

  test("patch with a matching _id or _creationTime is accepted, a different one refused", async () => {
    const current = await parity.step("query", "get", at(seeded, 1, "id"));
    const time = (o: unknown) => Reflect.get(Object(Reflect.get(Object(o), "ok")), "_creationTime");
    const [h, e] = await parity.step("mutation", "patch", {
      hosted: { id: seeded.hosted[1], partial: { rank: 3, _creationTime: time(current[0]) } },
      embedded: { id: seeded.embedded[1], partial: { rank: 3, _creationTime: time(current[1]) } },
    });
    expect("ok" in h && "ok" in e).toBe(true);
    const [h2, e2] = await parity.step(
      "mutation",
      "patch",
      at(seeded, 1, "id", { partial: { _creationTime: 1 } }),
    );
    expect("error" in h2 && "error" in e2).toBe(true);
    const [h3, e3] = await parity.step("mutation", "patch", {
      hosted: { id: seeded.hosted[1], partial: { _id: seeded.hosted[0] } },
      embedded: { id: seeded.embedded[1], partial: { _id: seeded.embedded[0] } },
    });
    expect("error" in h3 && "error" in e3).toBe(true);
  });

  test("replace drops every field the value leaves out", async () => {
    const [got] = await same(
      "mutation",
      "replace",
      at(seeded, 0, "id", { doc: { kind: "r", rank: 9 } }),
    );
    expect(got).toEqual({ ok: { _id: "#0", _creationTime: "@0", kind: "r", rank: 9 } });
  });

  test("a write that breaks the schema is refused before it lands", async () => {
    for (const doc of [{ kind: "a" }, { kind: 1, rank: 1 }, { kind: "a", rank: 1, extra: true }]) {
      const [h, e] = await parity.step("mutation", "insert", { doc });
      expect("error" in h).toBe(true);
      expect("error" in e).toBe(true);
    }
    const [h, e] = await parity.step(
      "mutation",
      "patch",
      at(seeded, 1, "id", { partial: { rank: "no" } }),
    );
    expect("error" in h && "error" in e).toBe(true);
    const [h2, e2] = await parity.step(
      "mutation",
      "patch",
      at(seeded, 1, "id", { unset: ["kind"] }),
    );
    expect("error" in h2 && "error" in e2).toBe(true);
    await same("query", "get", at(seeded, 1, "id"));
  });

  test("arguments are validated: an undeclared or missing argument is refused on both", async () => {
    const [h, e] = await parity.step("mutation", "insert", {
      doc: { kind: "a", rank: 1 },
      extra: 1,
    });
    expect("error" in h && "error" in e).toBe(true);
    const [h2, e2] = await parity.step("mutation", "insert", {});
    expect("error" in h2 && "error" in e2).toBe(true);
  });

  test("insert refuses system fields", async () => {
    for (const doc of [
      { kind: "a", rank: 1, _id: "x" },
      { kind: "a", rank: 1, _creationTime: 1 },
    ]) {
      const [h, e] = await parity.step("mutation", "insert", { doc });
      expect("error" in h).toBe(true);
      expect("error" in e).toBe(true);
    }
  });

  test("delete removes the row; deleting it again names the id the way Convex does", async () => {
    const [got] = await same("mutation", "remove", at(seeded, 1, "id"));
    expect(got).toEqual({ ok: null });
    const [h, e] = await parity.step("mutation", "remove", at(seeded, 1, "id"));
    expect(h).toMatchObject({ error: expect.stringMatching(/^Delete on non/) });
    expect(e).toEqual({
      error: `Delete on nonexistent document ID ${seeded.embedded[1]}`,
      name: "ConvexEmbeddedInvalidArgumentError",
    });
    const [h2, e2] = await parity.step(
      "mutation",
      "patch",
      at(seeded, 1, "id", { partial: { rank: 1 } }),
    );
    expect(h2).toMatchObject({ error: expect.stringMatching(/^Patch on non/) });
    expect(e2).toEqual({
      error: `Update on nonexistent document ID ${seeded.embedded[1]}`,
      name: "ConvexEmbeddedInvalidArgumentError",
    });
    const [h3, e3] = await parity.step(
      "mutation",
      "replace",
      at(seeded, 1, "id", { doc: { kind: "a", rank: 1 } }),
    );
    expect(h3).toMatchObject({ error: expect.stringMatching(/^Replace on non/) });
    expect(e3).toEqual({
      error: `Replace on nonexistent document ID ${seeded.embedded[1]}`,
      name: "ConvexEmbeddedInvalidArgumentError",
    });
  });

  test("deleting the same id twice in one mutation fails on both", async () => {
    const fresh = ids(await parity.step("mutation", "insert", { doc: { kind: "d", rank: 0 } }));
    const [h, e] = await parity.step("mutation", "remove", at(fresh, 0, "id", { twice: true }));
    expect("error" in h).toBe(true);
    expect("error" in e).toBe(true);
    const [kept] = await same("query", "get", at(fresh, 0, "id"));
    expect(kept).toMatchObject({ ok: { kind: "d" } });
  });

  test("normalizeId answers the id for its own table and null otherwise", async () => {
    const [own] = await same("query", "normalize", at(seeded, 0, "id", { table: "items" }));
    expect(own).toEqual({ ok: "#0" });
    const [other] = await same("query", "normalize", at(seeded, 0, "id", { table: "tags" }));
    expect(other).toEqual({ ok: null });
    const [garbage] = await same("query", "normalize", { table: "items", id: "not an id" });
    expect(garbage).toEqual({ ok: null });
    const [empty] = await same("query", "normalize", { table: "items", id: "" });
    expect(empty).toEqual({ ok: null });
  });

  test("db.get refuses a string that is no id, in a query and in a mutation alike", async () => {
    for (const [kind, name] of [
      ["query", "getRaw"],
      ["mutation", "getRawInMutation"],
    ] as const) {
      const [, e] = await parity.step(kind, name, { id: "not an id" });
      expect(e).toEqual({
        error: "Invalid argument `id` for `db.get`: not an id is not a valid Convex ID",
        name: "ConvexEmbeddedInvalidArgumentError",
      });
    }
  });

  test("db.get with a table refuses an id from another table on both", async () => {
    const [h, e] = await parity.step("query", "get", at(tag, 0, "id", { table: "items" }));
    expect("error" in h).toBe(true);
    expect("error" in e).toBe(true);
    const [own] = await same("query", "get", at(tag, 0, "id", { table: "tags" }));
    expect(own).toMatchObject({ ok: { name: "t" } });
    const [bare] = await same("query", "get", at(tag, 0, "id"));
    expect(bare).toMatchObject({ ok: { name: "t" } });
  });

  test("a failed mutation leaves nothing behind", async () => {
    const [before] = await same("query", "countItems", {});
    const [h, e] = await parity.step("mutation", "fail", {
      message: "boom",
      before: { kind: "z", rank: 0 },
    });
    expect(h).toEqual({ error: "boom", name: "Error" });
    expect(e).toEqual({ error: "boom", name: "Error" });
    const [after] = await same("query", "countItems", {});
    expect(after).toEqual(before);
  });

  test("a ConvexError carries its data out of a mutation", async () => {
    for (const data of ["plain", { code: 1, nested: [1n, null] }, null]) {
      const outcomes = await parity.step("mutation", "fail", { data });
      const [h, e] = parity.shapes(outcomes);
      expect(e).toEqual(h);
      expect(outcomes[1]).toEqual({ convex: data });
    }
  });
});
