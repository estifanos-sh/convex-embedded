import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
} from "@estifanos-sh/convex-embedded/schema";
import { v } from "convex/values";
import { e } from "@estifanos-sh/convex-embedded/values";

// A document's body is its blocks, each a row with its own rich text; the document and each
// block hold the order of the blocks beneath them as a list of their ids, so two writers who
// add, drop or move blocks at once merge rather than overwrite.
const order = () => e.doc(v.object({ blocks: v.optional(e.list(v.id("blocks"))) }));

const schema = defineEmbeddedSchema({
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
  blocks: replicatedTable({
    content: e.text({ marks: true }),
    children: order(),
    documentId: v.id("documents"),
    props: v.record(v.string(), v.any()),
    table: v.optional(v.any()),
    type: v.string(),
  }).index("by_documentId", ["documentId"]),
  documents: replicatedTable({
    body: order(),
    // A plain field: the deployment's run of each write decides it, and a write the app's own
    // rule refuses there (a published document is final) is kept as a revision of the document.
    status: v.optional(v.union(v.literal("draft"), v.literal("review"), v.literal("published"))),
    reviewer: v.optional(v.string()),
    slug: v.string(),
    title: e.text(),
    updatedAt: v.number(),
  })
    .index("by_slug", ["slug"])
    .index("by_updatedAt", ["updatedAt"])
    .searchIndex("search_title", { searchField: "title" }),
  // A document's likes and tags, beside it so the document list never materializes them.
  meta: replicatedTable({
    documentId: v.id("documents"),
    likes: e.count(),
    tags: e.set(v.string()),
  }).index("by_documentId", ["documentId"]),
  // A savepoint's blocks, by value, under the revision of their document it was taken with.
  savedBlocks: replicatedTable({
    block: v.id("blocks"),
    children: v.object({ blocks: v.optional(v.array(v.id("blocks"))) }),
    content: v.any(),
    documentId: v.id("documents"),
    props: v.record(v.string(), v.any()),
    revId: v.string(),
    table: v.optional(v.any()),
    type: v.string(),
  }).index("by_revId", ["revId"]),
  pins: localTable({
    documentId: v.id("documents"),
  }).index("by_documentId", ["documentId"]),
});

export default schema;
