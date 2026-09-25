import { expect, test } from "vitest";

import { getTimerTime } from "../../src/lib/time";
import { Host } from "../../src/storage/host";
import { type Addon, AddonTransport, NativeStore } from "../../src/storage/native";
import { Store } from "../../src/storage/store";
import type { DocRead, StoreSchema } from "../../src/storage/types";
import { nativeModule } from "../testkit/native";
import { temporaryPath as tmp } from "../testkit/runtime";

const schema: StoreSchema = {
  hash: "0".repeat(64),
  tables: [
    {
      name: "issues",
      placement: "replicated",
      columns: [{ name: "status" }],
      indexes: [{ name: "by_status", fields: ["status"] }],
    },
  ],
};

/** The addon with every call it answers counted. */
class Counted implements Addon {
  calls = 0;

  constructor(private readonly addon: Addon) {}

  call(request: Uint8Array): Promise<Uint8Array> | Uint8Array {
    this.calls += 1;
    return this.addon.call(request);
  }

  callSync(request: Uint8Array): Uint8Array {
    this.calls += 1;
    return this.addon.callSync(request);
  }

  close(): Promise<void> | void {
    return this.addon.close();
  }

  host(handler: (request: Uint8Array) => Promise<Uint8Array>): void {
    this.addon.host(handler);
  }
}

async function open(path: string): Promise<{ store: Store<NativeStore>; addon: Counted }> {
  const addon = new Counted(await nativeModule().Store.open(path));
  const host = new Host();
  return { store: new Store(new NativeStore(AddonTransport.open(addon, host), host)), addon };
}

function issue(id: string, status: string) {
  return {
    table: "issues",
    id,
    data: { title: id.toUpperCase(), status },
    cols: { status },
    creationTime: getTimerTime(),
  };
}

test("a document batch answers every read in order in one binding call, and a failed read fails alone", async () => {
  const { store, addon } = await open(tmp("native_doc_batch.db"));
  await store.setup(schema);
  await store.commit({ docWrites: [issue("a", "open"), issue("b", "closed")], deletes: [] });
  const batch = store.binding.doc.batch;
  if (batch === undefined) throw new Error("the native store answers document batches");
  const opened = {
    table: "issues",
    index: "by_status",
    bounds: [{ kind: "eq" as const, value: "open" }],
    order: "asc" as const,
  };
  const reads: DocRead[] = [
    { kind: "doc", table: "issues", id: "b" },
    { kind: "page", spec: opened },
    { kind: "doc", table: "missing", id: "a" },
    { kind: "version", table: "issues", id: "a" },
    { kind: "doc", table: "issues", id: "gone" },
  ];
  const before = addon.calls;
  const answers = await batch.read(reads);
  expect(addon.calls - before, "binding calls for five reads").toBe(1);

  expect(answers.map((answer) => answer.kind)).toEqual(["doc", "page", "error", "version", "doc"]);
  expect(answers[0]).toEqual({ kind: "doc", doc: await store.binding.doc.read("issues", "b") });
  expect(answers[1]).toEqual({ kind: "page", page: await store.binding.doc.page.read(opened) });
  expect(answers[3]).toEqual({
    kind: "version",
    version: await store.binding.doc.version.read("issues", "a"),
  });
  expect(answers[4]).toEqual({ kind: "doc", doc: undefined });
  const refused = answers[2];
  expect(refused?.kind === "error" ? refused.error.message : undefined).toMatch(/missing/);
  await store.close();
});

test("an empty document batch answers nothing in one call", async () => {
  const { store, addon } = await open(tmp("native_doc_batch_empty.db"));
  await store.setup(schema);
  const before = addon.calls;
  expect(await store.binding.doc.batch?.read([])).toEqual([]);
  expect(addon.calls - before).toBe(1);
  await store.close();
});
