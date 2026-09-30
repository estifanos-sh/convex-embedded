import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
} from "@estifanos-sh/convex-embedded/schema";
import { v } from "convex/values";
import { e } from "@estifanos-sh/convex-embedded/values";

// A structural document's top-level containers belong to whichever editor binding opens it,
// so the projection stays an open record instead of a shape the schema would have to guess.
// `e.doc` annotates the validator it is handed, so each field needs its own instance.
const bodyProjection = () => v.record(v.string(), v.any());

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
  documents: replicatedTable({
    body: e.doc(bodyProjection()),
    slug: v.string(),
    title: e.text(),
    updatedAt: v.number(),
  })
    .index("by_slug", ["slug"])
    .index("by_updatedAt", ["updatedAt"])
    .searchIndex("search_title", { searchField: "title" }),
  pins: localTable({
    documentId: v.id("documents"),
  }).index("by_documentId", ["documentId"]),
});

export default schema;
