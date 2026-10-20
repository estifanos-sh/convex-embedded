// The gate application's tables: what its database rows write and read, with the indexes their
// queries name.
import { defineSchema, defineTable } from "convex/server";
import { v } from "convex/values";

export default defineSchema({
  items: defineTable({
    n: v.number(),
    tag: v.optional(v.string()),
    text: v.optional(v.string()),
    nested: v.optional(v.object({ a: v.optional(v.number()), b: v.optional(v.array(v.number())) })),
    big: v.optional(v.int64()),
    bytes: v.optional(v.bytes()),
    flag: v.optional(v.boolean()),
    nothing: v.optional(v.null()),
  })
    .index("by_n", ["n"])
    .index("by_tag_n", ["tag", "n"])
    .index("by_nested", ["nested.a"])
    .searchIndex("search_text", { searchField: "text", filterFields: ["tag"] }),
});
