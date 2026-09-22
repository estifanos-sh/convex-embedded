import { temporaryPath as tmp } from "../testkit/runtime";
import { describe, expect, test } from "vitest";

import { tables, Writer } from "../../src/runtime/database";
import { Staged } from "../../src/runtime/transaction";
import { Ids } from "../../src/runtime/doc";
import { Field } from "../../src/runtime/field";
import type { StoreSchema } from "../../src/storage/types";
import { getTimerTime } from "../../src/lib/time";
import { native, nativeModule, openNativeStore } from "../testkit/native";
import { branded } from "../testkit/id";
import { first as head } from "../testkit/value";

const rootSchema: StoreSchema = {
  hash: "4".repeat(64),
  tables: [
    {
      name: "roots",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [{ field: "doc", kind: "doc", projection: { type: "object", value: {} } }],
    },
  ],
};

describe("native change journal", () => {
  test("an editor-shaped document pages its journal from the baseline to a resumable cursor", async () => {
    const store = await openNativeStore(nativeModule().Store, tmp("native_journal.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000009";
    await store.commit({
      deletes: [],
      docWrites: [
        { table: "roots", id: rowId, data: { doc: {} }, cols: {}, creationTime: getTimerTime() },
      ],
      freshIds: [{ table: "roots", id: rowId }],
      idMappings: [
        {
          table: "roots",
          localId: rowId,
          convexId: "roots:journal",
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });
    const apply = async (update: ArrayBuffer) => {
      const staged = new Staged();
      const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
      await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
      await store.commit(staged.batch());
    };
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      apply,
    );
    const { result: text } = await doc.author((author) => {
      const tree = author.tree();
      author.map.assign({ target: author.root, key: "blocks", value: tree });
      const block = author.map();
      author.tree.insert({ target: tree, parent: null, at: { type: "end" }, value: block });
      const text = author.text();
      author.map.assign({ target: block, key: "content", value: text });
      author.map.assign({ target: block, key: "type", value: "paragraph" });
      author.text.insert({ target: text, at: { type: "end" }, text: "hello" });
      return text;
    });
    await doc.flush();

    const first = await doc.change.list({ paginationOpts: { numItems: 64, cursor: null } });
    expect(first.isDone).toBe(true);
    expect(first.continueCursor).not.toBe("");
    const types = first.page.map((item) => item.type);
    expect(types).toContain("text");

    const idle = await doc.change.list({
      paginationOpts: { numItems: 64, cursor: first.continueCursor },
    });
    expect(idle.page).toEqual([]);
    expect(idle.isDone).toBe(true);
    expect(await doc.change.capture()).toBe(idle.continueCursor);

    await doc.author((author) => {
      author.text.insert({ target: text, at: { type: "end" }, text: "!" });
      return null;
    });
    await doc.flush();
    const next = await doc.change.list({
      paginationOpts: { numItems: 64, cursor: idle.continueCursor },
    });
    expect(next.page.map((item) => item.type)).toEqual(["text"]);
    expect(head(next.page).container.ref?.id.key).toBe(text.key);
    expect(head(next.page).origin.type).toBe("authoring");
    await doc.close();
  });

  // Waits on main 76667c51/663bd0a1 (text scalars named as runs) landing in the engine and binding.
  test("a long text typed one scalar at a time lists every scalar once, in one page", async () => {
    const store = await openNativeStore(nativeModule().Store, tmp("native_text_pages.db"));
    await store.setup(rootSchema);
    const rowId = "roots|00000000000040008000000000000010";
    await store.commit({
      deletes: [],
      docWrites: [
        { table: "roots", id: rowId, data: { doc: {} }, cols: {}, creationTime: getTimerTime() },
      ],
      freshIds: [{ table: "roots", id: rowId }],
      idMappings: [
        {
          table: "roots",
          localId: rowId,
          convexId: "roots:pages",
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });
    const apply = async (update: ArrayBuffer) => {
      const staged = new Staged();
      const writer = new Writer(store, tables(rootSchema), new Ids(), staged);
      await writer.field.merge("roots", branded("roots", rowId), "doc", { update });
      await store.commit(staged.batch());
    };
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "roots", rowId, field: "doc", kind: "doc" },
      apply,
    );
    const { result: text } = await doc.author((author) => {
      const text = author.text();
      author.map.assign({ target: author.root, key: "content", value: text });
      author.text.insert({ target: text, at: { type: "end" }, text: "0" });
      return text;
    });
    for (let index = 1; index < 300; index++) {
      await doc.author((author) => {
        author.text.insert({ target: text, at: { type: "end" }, text: String(index % 10) });
        return null;
      });
    }
    const active = await doc.container.get({ ref: { id: text, kind: "text" } });
    if (active?.state !== "active") throw new Error("text container is not active");
    let cursor: string | null = null;
    let scalars = 0;
    let pages = 0;
    for (;;) {
      const page = await active.handle.list({ paginationOpts: { numItems: 64, cursor } });
      pages++;
      scalars += page.page.reduce(
        (n, run) => n + run.scalars.reduce((m, span) => m + span.count, 0),
        0,
      );
      if (page.isDone) break;
      cursor = page.continueCursor;
    }
    // Every keystroke was its own insertion, so the one unmarked run names three hundred scalar
    // runs of one scalar each — and one page carries them all.
    expect(scalars).toBe(300);
    expect(pages).toBe(1);
    await doc.close();
  });
});
