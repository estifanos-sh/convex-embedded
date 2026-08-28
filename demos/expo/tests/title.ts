import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { titleFieldOptions, titleSpliceArgs } from "../src/title";
import type { TextSplice } from "../src/types";

// The package ships `./text` as an ESM-only subpath, and these tests load as CommonJS.
const textModule = import("@estifanos-sh/convex-embedded/text");

const rowId = "documents|row";

type WriteArgs = ReturnType<typeof titleSpliceArgs<typeof rowId>>;

function applySplice(value: string, splice: TextSplice): string {
  return value.slice(0, splice.index) + splice.insert + value.slice(splice.index + splice.delete);
}

/**
 * A stand-in for `documents:write`: it records the arguments the demo would send and folds the
 * splice into the live local value the next read observes, as the engine does.
 */
async function titleWriter(initial: string, fail?: Error) {
  const { createTextField } = await textModule;
  const state = { title: initial };
  const writes: WriteArgs[] = [];
  const field = createTextField(
    titleFieldOptions({
      read: () => state.title,
      write: async (splice, base) => {
        writes.push(titleSpliceArgs(rowId, splice, base));
        if (fail) throw fail;
        state.title = applySplice(state.title, splice);
        return await Promise.resolve({ title: state.title });
      },
    }),
  );
  return { field, state, writes };
}

function splices(writes: WriteArgs[]): (TextSplice & { base: string })[] {
  return writes.flatMap((write) => write.splices);
}

void describe("title splice arguments", () => {
  void it("never sends title alongside id", () => {
    const args = titleSpliceArgs(rowId, { index: 0, delete: 0, insert: "Hi" }, "base");

    assert.deepEqual(args, {
      id: rowId,
      splices: [{ index: 0, delete: 0, insert: "Hi", base: "base" }],
    });
    assert.equal("title" in args, false);
  });
});

void describe("collaborative title field", () => {
  void it("writes one guarded splice per authored edit", async () => {
    const { field, state, writes } = await titleWriter("");

    field.queue("Hi");
    field.flush();
    await field.settle();

    assert.equal(state.title, "Hi");
    assert.equal(writes.length, 1);
    const [splice] = splices(writes);
    assert.equal(splice?.index, 0);
    assert.equal(splice?.delete, 0);
    assert.equal(splice?.insert, "Hi");
    assert.match(splice?.base ?? "", /^[0-9a-f]{64}$/);
  });

  void it("carries the fingerprint of the value the splice was computed against", async () => {
    const { field, writes } = await titleWriter("");

    field.queue("Hi");
    field.flush();
    await field.settle();
    field.queue("Hi there");
    field.flush();
    await field.settle();

    const [first, second] = splices(writes);
    assert.equal(writes.length, 2);
    assert.notEqual(first?.base, second?.base);
    assert.equal(second?.index, 2);
    assert.equal(second?.delete, 0);
    assert.equal(second?.insert, " there");
  });

  void it("reports offsets in UTF-16 units so astral titles splice in range", async () => {
    const { field, state, writes } = await titleWriter("a");

    field.queue("😀a");
    field.flush();
    await field.settle();
    field.queue("😀");
    field.flush();
    await field.settle();

    const [insert, remove] = splices(writes);
    assert.deepEqual(
      { index: insert?.index, delete: insert?.delete, insert: insert?.insert },
      { index: 0, delete: 0, insert: "😀" },
    );
    assert.deepEqual(
      { index: remove?.index, delete: remove?.delete, insert: remove?.insert },
      { index: 2, delete: 1, insert: "" },
    );
    assert.equal(state.title, "😀");
  });

  void it("never writes a value that only arrived from replication", async () => {
    const { field, state, writes } = await titleWriter("");

    state.title = "Renamed elsewhere";
    field.adopt(state.title);
    field.flush();
    await field.settle();

    assert.equal(writes.length, 0);
  });

  void it("rebases an unconverged edit onto a title that changed underneath it", async () => {
    const { field, state, writes } = await titleWriter("");

    field.queue("Mine");
    state.title = "Theirs";
    field.adopt(state.title);
    assert.equal(field.isDirty, true);
    field.flush();
    await field.settle();

    assert.equal(state.title, "Mine");
    assert.equal(splices(writes).length, 1);
    assert.equal(field.isDirty, false);
  });

  void it("surfaces a failed write instead of reporting the title as saved", async () => {
    const failure = new Error("Document not found.");
    const { field, writes } = await titleWriter("", failure);

    field.queue("Hi");
    field.flush();
    await assert.rejects(field.settle(), failure);
    assert.equal(writes.length, 1);
  });
});
