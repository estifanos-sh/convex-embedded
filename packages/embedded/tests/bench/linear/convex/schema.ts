import { defineEmbeddedSchema, localTable } from "@estifanos-sh/convex-embedded/schema";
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
});
