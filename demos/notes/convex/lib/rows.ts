import { v } from "convex/values";

import {
  inviteRoleValidator,
  roleValidator,
  sealedComment,
  sealedFile,
  sealedName,
  sealedProps,
  sealedRich,
  sealedTitle,
} from "../schema";

// Each table's document as a query answers it, collaborative fields as their plain values, sealed
// ones as the validators that seal them, which the client opens for the application, or answers as
// their envelope where this device cannot open them (docs/spec/fields/sealed.yaml, Delivered). The `returns`
// of a replicated query is what types its answer: the generated builders import the API, so a
// handler's inferred type would be circular.

export const spaceRow = v.object({
  _id: v.id("spaces"),
  _creationTime: v.number(),
  kind: v.union(v.literal("shared"), v.literal("private")),
  pages: v.array(
    v.object({
      _id: v.optional(v.string()),
      parent: v.optional(v.union(v.string(), v.number())),
      page: v.id("pages"),
    }),
  ),
});

export const nameRow = v.object({
  _id: v.id("names"),
  _creationTime: v.number(),
  space: v.id("spaces"),
  name: sealedName,
});

export const personRow = v.object({
  _id: v.id("people"),
  _creationTime: v.number(),
  user: v.string(),
  name: v.string(),
});

export const memberRow = v.object({
  _id: v.id("members"),
  _creationTime: v.number(),
  space: v.id("spaces"),
  user: v.string(),
  name: v.string(),
  role: roleValidator,
});

export const inviteRow = v.object({
  _id: v.id("invites"),
  _creationTime: v.number(),
  space: v.id("spaces"),
  token: v.string(),
  role: inviteRoleValidator,
  name: v.string(),
  joined: v.optional(v.string()),
});

export const pageRow = v.object({
  _id: v.id("pages"),
  _creationTime: v.number(),
  space: v.id("spaces"),
  title: sealedTitle,
  text: v.string(),
  icon: v.optional(v.string()),
  trashedAt: v.optional(v.number()),
  updatedAt: v.number(),
  editedBy: v.optional(v.string()),
});

export const metaRow = v.object({
  _id: v.id("meta"),
  _creationTime: v.number(),
  space: v.id("spaces"),
  page: v.id("pages"),
  tags: v.array(v.string()),
  locked: v.optional(v.boolean()),
});

export const blockRow = v.object({
  _id: v.id("blocks"),
  _creationTime: v.number(),
  space: v.id("spaces"),
  page: v.id("pages"),
  parent: v.optional(v.id("blocks")),
  key: v.string(),
  type: v.string(),
  content: sealedRich,
  props: sealedProps,
  text: v.string(),
  seen: v.object({ stamp: v.optional(v.number()) }),
  stamp: v.optional(v.number()),
  table: v.optional(v.any()),
  editedAt: v.optional(v.number()),
  editedBy: v.optional(v.string()),
});

export const orderRow = v.object({
  _id: v.id("orders"),
  _creationTime: v.number(),
  space: v.id("spaces"),
  page: v.id("pages"),
  parent: v.optional(v.id("blocks")),
  above: v.optional(v.id("blocks")),
  blocks: v.array(v.id("blocks")),
});

const fileFields = {
  _id: v.id("files"),
  _creationTime: v.number(),
  space: v.id("spaces"),
  page: v.id("pages"),
  token: v.string(),
};

export const fileRow = v.object({ ...fileFields, file: sealedFile });

export const commentRow = v.object({
  _id: v.id("comments"),
  _creationTime: v.number(),
  space: v.id("spaces"),
  page: v.id("pages"),
  block: v.optional(v.id("blocks")),
  author: v.string(),
  name: v.string(),
  body: sealedComment,
  reactions: v.number(),
});
