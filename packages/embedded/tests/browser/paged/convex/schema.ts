import { defineEmbeddedSchema, replicatedTable } from "@estifanos-sh/convex-embedded/schema";
import { e } from "@estifanos-sh/convex-embedded/values";
import { v } from "convex/values";

export default defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.doc(v.object({ body: v.optional(v.any()) }), { storage: "paged" }),
    title: v.string(),
  }),
});
