import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
} from "@estifanos-sh/convex-embedded/schema";
import { defineTable } from "convex/server";
import { v } from "convex/values";
import { e } from "@estifanos-sh/convex-embedded/values";

export const roleValidator = v.union(v.literal("owner"), v.literal("editor"), v.literal("viewer"));

/** The roles an invite link joins as: an owner is made by another owner, never by a link. */
export const inviteRoleValidator = v.union(v.literal("editor"), v.literal("viewer"));

/** A block's rich text as a plain value: what a private space seals where a shared one merges. */
export const richValidator = v.object({
  text: v.string(),
  marks: v.array(v.object({ from: v.number(), to: v.number(), key: v.string(), value: v.any() })),
});

export const spanValue = v.union(v.string(), v.number(), v.boolean(), v.array(v.string()));
export const spanAttribute = v.object({ key: v.string(), value: spanValue });
/** A span event, `offset` milliseconds after its span's start. */
export const spanEvent = v.object({
  name: v.string(),
  offset: v.number(),
  attributes: v.array(spanAttribute),
});

const blockValue = v.object({ content: richValidator, props: v.record(v.string(), v.any()) });

// A private space seals what its members write to the space row's keyring; each mutation writing
// one of these takes the same validator, and a `space` argument naming the audience
// (docs/spec/fields/sealed.yaml). A sealed value holds plain values only, so a private block's
// text is one value the head run decides, where a shared block's merges per character.
export const sealedTitle = e.sealed(v.string(), "space");
export const sealedName = e.sealed(v.string(), "space");
export const sealedBlock = e.sealed(blockValue, "space");
export const sealedFile = e.sealed(v.id("_storage"), "space");
export const sealedComment = e.sealed(v.string(), "space");
export const sealedSaved = e.sealed(blockValue, "space");
const attached = { space: e.audience(v.id("spaces")), page: v.id("pages"), token: v.string() };

const schema = defineEmbeddedSchema({
  // A space is a workspace of pages: shared (its members read it plain) or private (sealed to its
  // `readers`). Its name is its `names` row.
  spaces: replicatedTable({
    kind: v.union(v.literal("shared"), v.literal("private")),
    pages: e.tree(v.object({ page: v.id("pages") })),
  }),
  // A space's name, one row a space. Apart from `spaces`, since a sealed field names its audience
  // by a required field of its own row (docs/spec/fields/sealed.yaml, Audience), which a space's
  // row, inserted before its id exists, cannot hold.
  names: replicatedTable({
    space: e.audience(v.id("spaces")),
    // A shared space's name; `""` in a private one, whose name is `sealed`.
    name: v.string(),
    sealed: v.optional(sealedName),
  }).index("by_space", ["space"]),
  // Convex Auth's users (`auth.ts`): one a passkey account, which the deployment alone reads.
  users: defineTable({}),
  // Each user's name, the username they signed up with (`people.ts`), held on their own device so
  // a handler naming its caller runs offline.
  people: replicatedTable({ user: v.string(), name: v.string() }).index("by_user", ["user"]),
  // Who may read and write a space, checked by every handler (principles.Authorization). `user` is
  // the member's principal (`lib/access.ts`, `caller`), `name` their username.
  members: replicatedTable({
    space: v.id("spaces"),
    user: v.string(),
    name: v.string(),
    role: roleValidator,
  })
    .index("by_user", ["user"])
    .index("by_space_and_user", ["space", "user"]),
  // A space's keyring members, one beside each `members` row a member's device wrote: each row is
  // the keyring's `Add` of its user, which makes the space a room its members' devices edit in
  // together, offline over P2P (docs/spec/sync/peers.yaml, Room). Apart from `members`, which the
  // deployment's own seed writes, since the deployment never decides a keyring's membership
  // (docs/spec/sync/keys.yaml, Added).
  readers: replicatedTable({
    space: v.id("spaces"),
    user: e.readers("space"),
  }).index("by_space_and_user", ["space", "user"]),
  // A space's invite links, each found by the token `keys.invite` answered for it, which links the
  // row to the keyring's `Invite` and which the joiner's `keys.unlock` of the link's text answers
  // too; `space` names no audience, so a joiner reads the row before it is a member
  // (docs/spec/sync/keys.yaml, Invited). `name` is the inviter's, as the link's page says it. One
  // person joins by a link: `joined` is their principal.
  invites: replicatedTable({
    space: v.id("spaces"),
    token: v.string(),
    role: inviteRoleValidator,
    name: v.string(),
    joined: v.optional(v.string()),
  })
    .index("by_token", ["token"])
    .index("by_space_and_joined", ["space", "joined"]),
  pages: replicatedTable({
    space: e.audience(v.id("spaces")),
    // A shared space's title; `""` in a private one, whose title is `sealed`.
    title: e.text(),
    sealed: v.optional(sealedTitle),
    icon: v.optional(v.string()),
    trashedAt: v.optional(v.number()),
    updatedAt: v.number(),
    // Who wrote the title, seal or icon at `updatedAt`, as `lib/access.ts` `edited` stamps it.
    editedBy: v.optional(v.string()),
  })
    .index("by_space_and_trashedAt_and_updatedAt", ["space", "trashedAt", "updatedAt"])
    .searchIndex("search_title", { searchField: "title", filterFields: ["space"] }),
  // A page's tags and lock, beside it so a block's write checks the lock without reading the page's
  // row, which a title's keystrokes write.
  meta: replicatedTable({
    space: e.audience(v.id("spaces")),
    page: v.id("pages"),
    tags: e.set(v.string()),
    locked: v.optional(v.boolean()),
  }).index("by_page", ["page"]),
  blocks: replicatedTable({
    space: e.audience(v.id("spaces")),
    page: v.id("pages"),
    // The block whose `orders` row lists this one; absent at the top level. A replay reads it as
    // the deployment holds it, so `blocks.ts` finds where a block is now, not where it was.
    parent: v.optional(v.id("blocks")),
    type: v.string(),
    // A shared space's text and props; a private one keeps `content` empty and `props` `{}`, and
    // seals both in `sealed`.
    content: e.rich(),
    props: v.record(v.string(), v.any()),
    // The copy of `content.text` the block search reads, written with it by `blocks.ts`: a
    // collaborative text, so it merges as `content` does and indexes the merged text; `""` in a
    // private space.
    text: e.text(),
    sealed: v.optional(sealedBlock),
    // The stamp of the text as this writer last saw it (see `stamp`).
    seen: e.object({ stamp: v.optional(v.number()) }),
    // A token of the rich text, written with it by `blocks.ts`. A replay reads this plain copy as
    // the deployment holds it and `seen.stamp` as the device read it; where they part, another
    // writer changed the text the device did not see.
    stamp: v.optional(v.number()),
    table: v.optional(v.any()),
    // When and by whom the block's text, kind or seal was last written, stamped by the write
    // itself (`lib/access.ts`, `edited`) so a page's last edit costs no write of the page's row.
    editedAt: v.optional(v.number()),
    editedBy: v.optional(v.string()),
  })
    .index("by_page", ["page"])
    .index("by_page_and_editedAt", ["page", "editedAt"])
    .index("by_parent", ["parent"])
    .searchIndex("search_text", { searchField: "text", filterFields: ["space"] }),
  // A page's block order: its top level (no `parent`), and the children of each block that has
  // had any. Apart from the blocks, as tags are apart from the page, so a structural edit under a
  // block writes this row and a keystroke in it writes the block's: neither conflicts with the
  // other (docs/spec/fields/log.yaml, Deferred). A block's row is made with its first child and
  // deleted with the block.
  orders: replicatedTable({
    space: e.audience(v.id("spaces")),
    page: v.id("pages"),
    parent: v.optional(v.id("blocks")),
    // `parent`'s own parent, as its block's `parent` holds it: an edit under `parent` walks up
    // through these rows, never reading a block a keystroke writes.
    above: v.optional(v.id("blocks")),
    // docs/spec/fields/kinds.yaml, Normalized
    blocks: e.list(v.id("blocks")),
  }).index("by_page_and_parent", ["page", "parent"]),
  // A stored file on a page, found by the token its block names. A shared space's row names its
  // `file` with its name, type and size; a private one's names only its `sealed` file, whose name
  // and type its block seals.
  files: replicatedTable(
    v.union(
      v.object({
        ...attached,
        file: v.id("_storage"),
        name: v.string(),
        contentType: v.string(),
        size: v.number(),
      }),
      v.object({ ...attached, sealed: sealedFile }),
    ),
  )
    .index("by_page", ["page"])
    .index("by_token", ["token"])
    .index("by_file", ["file"]),
  comments: replicatedTable({
    space: e.audience(v.id("spaces")),
    page: v.id("pages"),
    block: v.optional(v.id("blocks")),
    author: v.string(),
    name: v.string(),
    // A shared space's comment; `""` in a private one, whose comment is `sealed`.
    body: e.text(),
    sealed: v.optional(sealedComment),
    reactions: e.count(),
  }).index("by_page", ["page"]),
  // A savepoint's blocks, by value, under the revision of their page it was taken with. A private
  // block's envelope is copied whole into `sealed` and back on restore, never answered.
  savedBlocks: replicatedTable({
    space: e.audience(v.id("spaces")),
    page: v.id("pages"),
    block: v.id("blocks"),
    revId: v.string(),
    parent: v.optional(v.id("blocks")),
    type: v.string(),
    content: v.any(),
    props: v.record(v.string(), v.any()),
    text: v.string(),
    sealed: v.optional(sealedSaved),
    seen: v.object({ stamp: v.optional(v.number()) }),
    stamp: v.optional(v.number()),
    table: v.optional(v.any()),
  }).index("by_page_and_revId", ["page", "revId"]),
  // A savepoint's block orders, by value, beside its `savedBlocks`.
  savedOrders: replicatedTable({
    space: e.audience(v.id("spaces")),
    page: v.id("pages"),
    order: v.id("orders"),
    revId: v.string(),
    parent: v.optional(v.id("blocks")),
    above: v.optional(v.id("blocks")),
    blocks: v.array(v.id("blocks")),
  }).index("by_page_and_revId", ["page", "revId"]),
  // This device's favorites and the pages it opened last: never replicated.
  pins: localTable({ page: v.id("pages") }).index("by_page", ["page"]),
  // The finished spans each demo's exporter posts to `/telemetry`: the deployment's alone, never
  // replicated (docs/spec/sync/status.yaml, Exported).
  telemetry: defineTable({
    name: v.string(),
    platform: v.string(),
    device: v.string(),
    build: v.string(),
    deployment: v.string(),
    start: v.number(),
    duration: v.number(),
    error: v.optional(v.string()),
    attributes: v.array(spanAttribute),
    events: v.array(spanEvent),
  }).index("by_start", ["start"]),
  // Each function execution a webhook log stream posts to `/telemetry/executions`, keyed by its
  // request id: the server time, retries and write conflicts beside the client spans.
  executions: defineTable({
    requestId: v.string(),
    path: v.string(),
    type: v.string(),
    status: v.string(),
    error: v.optional(v.string()),
    start: v.number(),
    executionMs: v.number(),
    userMs: v.optional(v.number()),
    retries: v.number(),
    conflict: v.optional(v.object({ table: v.string(), source: v.string() })),
    read: v.number(),
    written: v.number(),
  })
    .index("by_request", ["requestId"])
    .index("by_start", ["start"]),
  recent: localTable({ page: v.id("pages"), at: v.number() })
    .index("by_page", ["page"])
    .index("by_at", ["at"]),
});

export default schema;
