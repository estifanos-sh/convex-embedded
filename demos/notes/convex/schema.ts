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
    // `stamp` beside the order: the stamp of the text as this writer last saw it (see `stamp`).
    children: e.doc(
      v.object({ blocks: v.optional(e.list(v.id("blocks"))), stamp: v.optional(v.number()) }),
    ),
    documentId: v.id("documents"),
    // The block whose children order holds this one; absent at the top level. A replay reads it
    // as the deployment holds it, so `blocks.ts` finds where a block is now, not where it was.
    parent: v.optional(v.id("blocks")),
    props: v.record(v.string(), v.any()),
    // A token of the rich text, written with it by `blocks.ts`. A replay reads this plain copy as
    // the deployment holds it and `children.stamp` as the device read it; where they part, another
    // writer changed the text the device did not see.
    stamp: v.optional(v.number()),
    table: v.optional(v.any()),
    type: v.string(),
  })
    .index("by_documentId", ["documentId"])
    .index("by_parent", ["parent"]),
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
    children: v.object({
      blocks: v.optional(v.array(v.id("blocks"))),
      stamp: v.optional(v.number()),
    }),
    content: v.any(),
    documentId: v.id("documents"),
    parent: v.optional(v.id("blocks")),
    props: v.record(v.string(), v.any()),
    revId: v.string(),
    stamp: v.optional(v.number()),
    table: v.optional(v.any()),
    type: v.string(),
  }).index("by_revId", ["revId"]),
  pins: localTable({
    documentId: v.id("documents"),
  }).index("by_documentId", ["documentId"]),
});

export default schema;
