import { defineEmbeddedSchema } from "@estifanos-sh/convex-embedded/schema";
import { defineTable } from "convex/server";
import { v } from "convex/values";

import demo from "../../../../../demos/app/convex/schema";

// The demo's tables, and `notes`, a hosted table the search parity law ranks rows of on the
// deployment beside a device store holding the same rows.
export default defineEmbeddedSchema({
  ...demo.source,
  notes: defineTable({
    key: v.number(),
    body: v.string(),
    team: v.optional(v.string()),
  }).searchIndex("search_body", { searchField: "body", filterFields: ["team"] }),
});
