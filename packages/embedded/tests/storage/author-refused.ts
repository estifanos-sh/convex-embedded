import { describe, expect, test } from "vitest";

import type { FieldValue } from "../../src/merge/binding";
import { Plan, type PlanGroup } from "../../src/merge/plan";
import type { StoreSchema } from "../../src/storage/types";
import { opened } from "../testkit/field";
import { nativeModule, openNativeStore } from "../testkit/native";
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

describe("a commit that is refused authors nothing", () => {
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
    const at = { table: "documents", rowId, field: "outline" };
    const before = await store.merge.writer.read(at, "doc");
    const plan = new Plan<"map", FieldValue<unknown>>("map");
    key("refused")(plan.group);
    await expect(
      store.commit({
        deletes: [],
        docWrites: [{ table: "missing", id: rowId, data: {}, cols: {}, creationTime: 2 }],
        mergeOps: [
          {
            table: at.table,
            id: rowId,
            field: at.field,
            seed: {},
            plan: JSON.stringify(plan.commands(null)),
            group: before.group,
          },
        ],
      }),
    ).rejects.toThrow();
    expect(await store.merge.writer.read(at, "doc")).toEqual(before);
    const doc = await opened<unknown, "map">(store, { ...at, kind: "doc" });
    await doc.author(key("kept"));
    expect(await store.merge.value.read(at)).toEqual({ kept: "kept" });
    await doc.close();
    await store.close();
  });
});
