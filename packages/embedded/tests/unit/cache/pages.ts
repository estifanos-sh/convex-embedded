import { expect, test } from "vitest";

import type { CachedValue } from "../../../src/storage/cache";
import { PageIndex } from "../../../src/storage/pages";
import type { DocPage } from "../../../src/storage/types";

/** A row held by several cached pages reaches each of them until each is dropped. */

function page(ids: readonly string[]): CachedValue<DocPage> {
  return {
    bytes: 0,
    shareable: true,
    table: "t",
    value: { cursor: null, docs: ids.map((_id, at) => ({ _id, _creationTime: at })) },
  };
}

function reached(index: PageIndex, id: string, table = "t"): string[] {
  const into = new Set<string>();
  index.reach(table, id, undefined, into);
  return [...into].sort();
}

test("a row reaches every page holding it, and none once they are dropped", () => {
  const index = new PageIndex();
  index.add("a", page(["x", "y"]));
  index.add("b", page(["y", "z"]));
  index.add("c", page(["y"]));
  expect(reached(index, "x")).toEqual(["a"]);
  expect(reached(index, "y")).toEqual(["a", "b", "c"]);
  expect(reached(index, "y", "other")).toEqual([]);
  index.drop("b");
  expect(reached(index, "y")).toEqual(["a", "c"]);
  expect(reached(index, "z")).toEqual([]);
  index.drop("a");
  index.drop("c");
  expect(reached(index, "y")).toEqual([]);
  index.add("a", page(["y"]));
  index.add("a", page(["y"]));
  index.drop("a");
  expect(reached(index, "y")).toEqual([]);
});
