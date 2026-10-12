import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
} from "@estifanos-sh/convex-embedded/schema";
import { e } from "@estifanos-sh/convex-embedded/values";
import { defineTable } from "convex/server";
import { v } from "convex/values";

export default defineEmbeddedSchema({
  issues: localTable({
    key: v.string(),
    team: v.string(),
    state: v.string(),
    assignee: v.string(),
    priority: v.number(),
    sortOrder: v.number(),
    title: v.string(),
    description: v.string(),
    createdAt: v.number(),
    updatedAt: v.number(),
  })
    .index("by_team_state", ["team", "state", "sortOrder"])
    .index("by_assignee", ["assignee", "updatedAt"]),
  labels: localTable({ key: v.string(), name: v.string(), color: v.string() }),
  issueLabels: localTable({ issue: v.id("issues"), label: v.id("labels") })
    .index("by_label", ["label"])
    .index("by_issue", ["issue"]),
  comments: localTable({
    issue: v.id("issues"),
    author: v.string(),
    body: v.string(),
    createdAt: v.number(),
  }).index("by_issue", ["issue", "createdAt"]),
  // The collaborative fields the `text` and `items` workloads write: device functions cannot
  // write one, so these are replicated, and with no deployment their writes stay on the device.
  // The replication workloads seed their notes under a run of their own and list only those.
  notes: replicatedTable({
    body: e.text({ marks: true }),
    doc: e.doc(v.object({ items: v.optional(e.list(v.object({ n: v.number() }))) })),
    run: v.optional(v.string()),
  }).index("by_run", ["run"]),
  /** Rows the platform-floor workload writes and watches (`proto-floor`): hosted only. */
  floor: defineTable({ n: v.number() }),
});
