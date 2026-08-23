import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
} from "@estifanos-sh/convex-embedded/schema";
import { defineTable } from "convex/server";
import { v } from "convex/values";
import { e } from "@estifanos-sh/convex-embedded/values";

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
    body: e.text(),
    slug: v.string(),
    title: v.string(),
    updatedAt: v.number(),
  })
    .index("by_slug", ["slug"])
    .index("by_title", ["title"])
    .index("by_updatedAt", ["updatedAt"]),
  issues: replicatedTable({
    expanded: e.local(v.boolean()),
    body: e.text(),
    title: v.string(),
  }).index("by_title", ["title"]),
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
