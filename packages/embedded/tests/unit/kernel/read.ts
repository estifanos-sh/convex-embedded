import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { fromHex } from "../../../src/kernel/identity.js";
import {
  cutPage,
  cutTextRun,
  listCursor,
  mapSemanticKey,
  markKeyOrder,
  PAGE_MAX_BYTES,
  resumeCursor,
  routeOrder,
  setSemanticKey,
  type ReadSelector,
} from "../../../src/kernel/read.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/binding/behavior.json", import.meta.url),
    "utf8",
  ),
) as {
  listOrder: {
    containerIdHex: string;
    pageItems: number;
    set: { entries: { name: string; valueDigestHex: string }[]; expectedPages: string[][] };
    map: { keys: string[]; expectedPages: string[][] };
    textMark: { keys: string[]; expectedPages: string[][] };
  };
  pageEncoding: {
    maximumBytes: number;
    cases: {
      name: string;
      itemCount: number;
      itemBytes: number;
      lastItemBytes?: number;
      expectedItems: number;
      expectedBytes: number;
      continuation: boolean;
    }[];
    textRun: {
      text: string;
      pageScalars: number;
      expectedScalars: number;
      expectedUtf8Bytes: number;
      continuation: boolean;
    };
  };
};

const { listOrder, pageEncoding } = corpus;
const container = fromHex(listOrder.containerIdHex);

/** Cut an already-ordered sequence into the pages the corpus expects, at its page size. */
const paginate = <Item>(items: readonly Item[], size: number): Item[][] => {
  const pages: Item[][] = [];
  for (let at = 0; at < items.length; at += size) pages.push(items.slice(at, at + size));
  return pages;
};

describe("bounded container list order", () => {
  it("walks a set by route over the container-scoped value digest", async () => {
    const ordered = await routeOrder("set", listOrder.set.entries, (entry) =>
      setSemanticKey(container, fromHex(entry.valueDigestHex)),
    );
    expect(
      paginate(
        ordered.map((entry) => entry.name),
        listOrder.pageItems,
      ),
    ).toEqual(listOrder.set.expectedPages);
  });

  it("walks a map by route over the container-scoped framed key", async () => {
    const ordered = await routeOrder("map", listOrder.map.keys, (key) =>
      mapSemanticKey(container, key),
    );
    expect(paginate([...ordered], listOrder.pageItems)).toEqual(listOrder.map.expectedPages);
  });

  it("walks mark keys by raw UTF-8 bytes, which is a different order than the route", () => {
    expect(paginate([...markKeyOrder(listOrder.textMark.keys)], listOrder.pageItems)).toEqual(
      listOrder.textMark.expectedPages,
    );
    // The same three keys, so the difference is the ordering rule rather than the input: an
    // unordered container is routed and a mark page is not.
    expect(listOrder.textMark.keys).toEqual(listOrder.map.keys);
    expect(listOrder.textMark.expectedPages).not.toEqual(listOrder.map.expectedPages);
  });

  it("is neither insertion order nor a JavaScript string sort", () => {
    const flat = listOrder.map.expectedPages.flat();
    expect(flat).not.toEqual(listOrder.map.keys);
    // `sort()` compares UTF-16 code units, so the astral key sorts on its leading surrogate and
    // lands ahead of the private-use block; in UTF-8 it lands after it.
    expect(listOrder.textMark.expectedPages.flat()).not.toEqual(
      [...listOrder.textMark.keys].sort(),
    );
  });
});

describe("the page byte ceiling", () => {
  for (const scenario of pageEncoding.cases) {
    it(`stops at the ceiling for the ${scenario.name} case`, () => {
      const sizes = Array.from({ length: scenario.itemCount }, (_unused, index) =>
        index === scenario.itemCount - 1 && scenario.lastItemBytes !== undefined
          ? scenario.lastItemBytes
          : scenario.itemBytes,
      );
      const cut = cutPage(sizes, 64, (size) => size);
      expect(cut.page.length).toBe(scenario.expectedItems);
      expect(cut.bytes).toBe(scenario.expectedBytes);
      expect(cut.isDone).toBe(!scenario.continuation);
      expect(cut.bytes).toBeLessThanOrEqual(PAGE_MAX_BYTES);
    });
  }

  it("encodes only what it might return, never the whole collection it then trims", () => {
    let encoded = 0;
    const cut = cutPage(
      Array.from({ length: 64 }, () => 1_024),
      2,
      (size) => {
        encoded += 1;
        return size;
      },
    );
    expect(cut.page.length).toBe(2);
    // The item bound is reached first, so the other 62 are never encoded. An implementation that
    // builds the whole result and cuts it afterwards encodes all 64 to return two.
    expect(encoded).toBe(2);
  });

  it("refuses an item that could not fit any page, rather than returning an empty one", () => {
    expect(() => cutPage([PAGE_MAX_BYTES + 1], 64, (size) => size)).toThrow(/itemUnpageable/u);
  });

  it("bounds a text run in Unicode scalars, not UTF-16 code units", () => {
    const run = cutTextRun(pageEncoding.textRun.text, pageEncoding.textRun.pageScalars);
    expect(run.scalars).toBe(pageEncoding.textRun.expectedScalars);
    expect(run.utf8Bytes).toBe(pageEncoding.textRun.expectedUtf8Bytes);
    expect(run.isDone).toBe(!pageEncoding.textRun.continuation);
    // Counting `text.length` would take 64 code units, which is half as many of these characters.
    expect(pageEncoding.textRun.text.length).toBeGreaterThan(run.scalars);
    expect([...run.text].length).toBe(run.scalars);
  });
});

describe("the continuation cursor", () => {
  const selector: ReadSelector = {
    lineageKey: new Uint8Array(32).fill(7),
    epoch: 3n,
    container,
    kind: "map.list",
    selector: new Uint8Array(),
    snapshot: new Uint8Array(32).fill(9),
  };

  it("resumes only the read it was cut from", async () => {
    const cursor = await listCursor(selector, 2);
    await expect(resumeCursor(cursor, selector)).resolves.toBe(2);
  });

  it("refuses a cursor whose selector differs, so a substituted key cannot page a foreign sequence", async () => {
    const cursor = await listCursor(selector, 2);
    for (const altered of [
      { ...selector, kind: "set.list" },
      { ...selector, container: new Uint8Array(container.length).fill(2) },
      { ...selector, epoch: 4n },
      { ...selector, lineageKey: new Uint8Array(32).fill(8) },
      { ...selector, selector: new Uint8Array([1]) },
    ]) {
      await expect(resumeCursor(cursor, altered)).rejects.toThrow(/cursorSelectorMismatch/u);
    }
  });

  it("goes stale when the materialized cut moves, since no hidden snapshot is retained for it", async () => {
    const cursor = await listCursor(selector, 2);
    const invalidated = { ...selector, snapshot: new Uint8Array(32).fill(10) };
    await expect(resumeCursor(cursor, invalidated)).rejects.toThrow(/cursorSelectorMismatch/u);
  });

  it("reports a corrupt cursor as malformed rather than as a selector mismatch", async () => {
    await expect(resumeCursor("not-a-cursor", selector)).rejects.toThrow(/cursorMalformed/u);
    await expect(resumeCursor("cl1_" + "z".repeat(64) + ".0", selector)).rejects.toThrow(
      /cursorMalformed/u,
    );
  });

  it("stays under the 256-byte ceiling however long the selector is", async () => {
    const long: ReadSelector = { ...selector, selector: new Uint8Array(4_096).fill(1) };
    const cursor = await listCursor(long, 0);
    expect(new TextEncoder().encode(cursor).length).toBeLessThanOrEqual(256);
  });
});
