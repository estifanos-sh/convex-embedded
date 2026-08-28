import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
} from "@estifanos-sh/convex-embedded/schema";
import { defineTable } from "convex/server";
import { v } from "convex/values";
import { e } from "@estifanos-sh/convex-embedded/values";

// A structural Loro document's top-level containers belong to whichever editor binding opens it,
// so the projection stays an open record instead of a shape the schema would have to guess.
// `e.loro` annotates the validator it is handed, so each field needs its own instance.
const bodyProjection = () => v.record(v.string(), v.any());

const schema = defineEmbeddedSchema({
  benchmarkBlocks: defineTable({
    blockId: v.string(),
    documentId: v.string(),
    order: v.number(),
    projection: v.string(),
    revision: v.number(),
    runId: v.string(),
  })
    .index("by_runId_and_blockId", ["runId", "blockId"])
    .index("by_runId_and_documentId_and_order", ["runId", "documentId", "order"]),
  benchmarkDocuments: defineTable({
    documentId: v.string(),
    projection: v.string(),
    revision: v.number(),
    runId: v.string(),
  }).index("by_runId_and_documentId", ["runId", "documentId"]),
  benchmarkUpdates: defineTable({
    blockId: v.string(),
    bytes: v.bytes(),
    commitTs: v.commitTs(),
    documentId: v.string(),
    runId: v.string(),
    updateId: v.string(),
  })
    .index("by_runId_and_blockId", ["runId", "blockId"])
    .index("by_runId_and_blockId_and_commitTs_and_updateId", [
      "runId",
      "blockId",
      "commitTs",
      "updateId",
    ]),
  attachments: replicatedTable({
    contentType: v.string(),
    documentId: v.id("documents"),
    name: v.string(),
    size: v.number(),
    storageId: v.id("_storage"),
    token: v.string(),
  })
    .index("by_documentId", ["documentId"])
    .index("by_storageId", ["storageId"])
    .index("by_token", ["token"]),
  documents: replicatedTable({
    expanded: e.local(v.boolean()),
    body: e.loro(bodyProjection()),
    slug: v.string(),
    title: e.text(),
    updatedAt: v.number(),
  })
    .index("by_slug", ["slug"])
    .index("by_updatedAt", ["updatedAt"]),
  issues: replicatedTable({
    expanded: e.local(v.boolean()),
    body: e.loro(bodyProjection()),
    title: e.text(),
  }),
  pins: localTable({
    documentId: v.id("documents"),
  }).index("by_documentId", ["documentId"]),
  preferences: localTable({
    theme: v.string(),
  }),
  setupState: localTable({
    version: v.number(),
  }),
});

export default schema;
