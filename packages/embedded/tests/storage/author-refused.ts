import { describe, expect, test } from "vitest";

import type { FieldValue } from "../../src/merge/binding";
import type { PlanGroup } from "../../src/merge/plan";
import { tables, Writer } from "../../src/runtime/database";
import { Ids } from "../../src/runtime/doc";
import { Field } from "../../src/runtime/field";
import { Staged } from "../../src/runtime/transaction";
import type { StoreSchema } from "../../src/storage/types";
import { branded } from "../testkit/id";
import { native, nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath as tmp } from "../testkit/runtime";

const schema: StoreSchema = {
  hash: "b".repeat(64),
  tables: [
    {
      name: "documents",
      placement: "replicated",
      columns: [],
      indexes: [],
      mergeFields: [{ field: "outline", kind: "doc", projection: { type: "object", value: {} } }],
    },
  ],
};
const rowId = "documents|00000000000040008000000000000002";
const key = (name: string) => (group: PlanGroup<"map", FieldValue<unknown>>) => {
  group.map.assign({ target: group.root, key: name, value: name });
  return null;
};

describe("a group whose apply is refused authors nothing", () => {
  test("the field's next group still authors and applies", async () => {
    const store = await openNativeStore(nativeModule().Store, tmp("author_refused.db"));
    await store.setup(schema);
    await store.commit({
      deletes: [],
      docWrites: [
        { table: "documents", id: rowId, data: { outline: {} }, cols: {}, creationTime: 1 },
      ],
      freshIds: [{ table: "documents", id: rowId }],
      idMappings: [
        {
          table: "documents",
          localId: rowId,
          convexId: "documents:refused",
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });
    let refuse = true;
    const doc = await Field.open<unknown, "map">(
      native(store),
      { table: "documents", rowId, field: "outline", kind: "doc" },
      async (update) => {
        if (refuse) throw new Error("authorize refused");
        const staged = new Staged();
        const writer = new Writer(store, tables(schema), new Ids(), staged);
        await writer.field.merge("documents", branded("documents", rowId), "outline", { update });
        await store.commit(staged.batch());
      },
    );
    await expect(doc.author(key("refused"))).rejects.toThrow("authorize refused");
    refuse = false;
    await doc.author(key("kept"));
    expect(await store.merge.value.read({ table: "documents", rowId, field: "outline" })).toEqual({
      kept: "kept",
    });
    await doc.close();
    await store.close();
  });
});
