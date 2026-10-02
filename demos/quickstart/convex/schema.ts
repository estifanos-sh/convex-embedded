import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
} from "@estifanos-sh/convex-embedded/schema";
import { e } from "@estifanos-sh/convex-embedded/values";
import { defineTable } from "convex/server";
import { v } from "convex/values";

export default defineEmbeddedSchema({
  notes: replicatedTable({
    title: v.string(),
    body: e.text(),
    likes: e.count(),
    tags: e.set(v.string()),
    photo: v.optional(v.id("_storage")),
    updatedAt: v.number(),
  })
    .index("by_updatedAt", ["updatedAt"])
    .searchIndex("search_body", { searchField: "body" }),
  drafts: localTable({ noteId: v.id("notes"), text: v.string() }).index("by_noteId", ["noteId"]),
  events: defineTable({ kind: v.string(), at: v.number() }),
});
