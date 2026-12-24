import type { Opener } from "@estifanos-sh/convex-embedded/server";
import { type GenericId, v, type Value } from "convex/values";

import { internal } from "./_generated/api";
import { replicated, revisions, type MutationCtx } from "./_embedded/samples";
import type { Role } from "./lib/access";
import { attachmentPath } from "./lib/attachments";
import { copied, plainRich, plainText } from "./lib/blocks";
import { between } from "./lib/order";
import { save } from "./lib/saved";
import { read as readTime } from "./time";
import { defaults } from "../lib/kinds";
import type { Rich } from "../lib/rich";

export const experimental_reuseContext = true;

// The workspace a person would have made, which the harnesses that drive the apps and take their
// screenshots start from: two shared spaces with members, a tree three deep, a page with every
// block kind, comments, a savepoint and a trashed page. It is written from the command line,
// `convex run seed:run '{"name":"robel"}'` once `robel` signed up, never from a screen. Ada and
// Grace are members no one signs in as. A shared space's sealed fields are written plain in the one
// transaction that inserts the space, the only one whose plain write the deployment admits before a
// device roots the space keyless (docs/spec/fields/sealed.yaml, Rooted). A private space's titles
// and blocks are sealed by its members' devices, which the deployment cannot do: a device's harness
// makes that space, and the refused edit History shows is a device's own (`lock`).

type PageId = GenericId<"pages">;
type SpaceId = GenericId<"spaces">;
type BlockId = GenericId<"blocks">;
type Mark = { from: number; to: number; key: string; value: string | boolean };

const history = revisions("pages");

export const IMAGE = { width: 480, height: 270, name: "launch-timeline.png" };

const DAY = 24 * 60 * 60 * 1000;

/** The principal of a sample member, which no Convex Auth user ever is. */
const sample = (name: string): string => `sample|${name.toLowerCase()}`;

const PEOPLE = [
  { name: "Ada", role: "editor" },
  { name: "Grace", role: "viewer" },
] as const satisfies readonly { name: string; role: Role }[];

/** One block of a page: its kind, text, marks, and the blocks nested under it. */
type Draft = {
  type: string;
  text?: string;
  props?: Record<string, string | number | boolean>;
  marks?: Mark[];
  table?: { cells: string[] }[];
  image?: true;
  children?: Draft[];
};

const paragraph = (text: string, marks?: Mark[]): Draft => ({ type: "paragraph", text, marks });
const heading = (level: number, text: string): Draft => ({
  type: "heading",
  text,
  props: { level },
});

const SHOWCASE: Draft[] = [
  paragraph(
    "Beta opens to the first hundred teams on March 3. Everything below is what has to be true by then.",
    [
      { from: 0, to: 4, key: "bold", value: true },
      { from: 41, to: 48, key: "italic", value: true },
    ],
  ),
  {
    type: "callout",
    text: "Feature freeze is February 24. Anything later ships in the first patch.",
  },
  heading(1, "Goals"),
  { type: "numberedListItem", text: "Every write survives a flaky connection" },
  { type: "numberedListItem", text: "Sign-in to first page in under a minute" },
  { type: "numberedListItem", text: "Private spaces stay private, even from us" },
  heading(2, "Scope"),
  {
    type: "bulletListItem",
    text: "Pages, nested pages and every block kind",
    children: [{ type: "bulletListItem", text: "Images and files attach offline" }],
  },
  { type: "bulletListItem", text: "Sharing with roles: owner, editor, viewer" },
  { type: "bulletListItem", text: "History with savepoints and restore" },
  heading(2, "Checklist"),
  { type: "checkListItem", text: "Write the launch post", props: { checked: true } },
  { type: "checkListItem", text: "Record the two-minute demo", props: { checked: true } },
  { type: "checkListItem", text: "Load test with 10,000 pages", props: { checked: false } },
  {
    type: "toggleListItem",
    text: "Why March and not February?",
    children: [paragraph("Two teams asked for a week of overlap with their own release.")],
  },
  heading(3, "Notes"),
  { type: "quote", text: "Ship the smallest thing that is still a whole product." },
  {
    type: "codeBlock",
    text: 'await ctx.db.patch(page, { title: "Launch plan" });',
    props: { language: "typescript" },
  },
  { type: "divider" },
  {
    type: "table",
    table: [
      { cells: ["Milestone", "Owner", "Date"] },
      { cells: ["Feature freeze", "Ada", "Feb 24"] },
      { cells: ["Private beta", "Robel", "Mar 3"] },
      { cells: ["Public launch", "Grace", "Apr 14"] },
    ],
  },
  { type: "image", image: true },
  paragraph("Questions go in the comments on this page.", [
    { from: 20, to: 28, key: "underline", value: true },
    { from: 32, to: 41, key: "textColor", value: "blue" },
  ]),
];

/** A page: its icon, title and blocks, the pages under it, and whether it sits in the trash. */
type Outline = {
  icon: string;
  title: string;
  blocks?: Draft[];
  pages?: Outline[];
  showcase?: true;
  trashed?: true;
};

const SPACES: { name: string; pages: Outline[] }[] = [
  {
    name: "Product",
    pages: [
      {
        icon: "🧭",
        title: "Roadmap",
        blocks: [paragraph("What we build this year, a quarter at a time.")],
        pages: [
          {
            icon: "🎯",
            title: "Q1 planning",
            blocks: [paragraph("Three bets for the first quarter.")],
            pages: [
              {
                icon: "✅",
                title: "Launch checklist",
                blocks: [
                  {
                    type: "checkListItem",
                    text: "Pricing page reviewed",
                    props: { checked: true },
                  },
                  { type: "checkListItem", text: "Status page live", props: { checked: false } },
                  { type: "checkListItem", text: "Support rota agreed", props: { checked: false } },
                ],
              },
            ],
          },
          { icon: "📣", title: "Launch plan", showcase: true, blocks: SHOWCASE },
        ],
      },
      {
        icon: "🎨",
        title: "Design principles",
        blocks: [
          heading(2, "Calm by default"),
          paragraph("Color is rare. The page is paper and ink; the accent marks one action."),
          heading(2, "Nothing swaps"),
          paragraph("What a person sees is what is saved. No placeholder ever turns into text."),
        ],
      },
      {
        icon: "📝",
        title: "Old meeting notes",
        trashed: true,
        blocks: [paragraph("Superseded by the roadmap.")],
      },
    ],
  },
  {
    name: "Engineering",
    pages: [
      {
        icon: "🏛️",
        title: "Architecture",
        blocks: [paragraph("One store on each device, one deployment, and the protocol between.")],
        pages: [
          {
            icon: "🔁",
            title: "Sync protocol",
            blocks: [
              paragraph("A device pushes its writes in order and pulls pages of what changed."),
              { type: "bulletListItem", text: "Every write is applied or refused, never lost" },
              { type: "bulletListItem", text: "A refused write stays in History" },
            ],
          },
        ],
      },
      {
        icon: "🚨",
        title: "On-call runbook",
        blocks: [
          { type: "numberedListItem", text: "Check the status page" },
          { type: "numberedListItem", text: "Page the owner of the failing function" },
          { type: "numberedListItem", text: "Write up what happened within a day" },
        ],
      },
    ],
  },
];

const COMMENTS = [
  { by: "Ada", body: "Can we move the load test before the freeze?", reactions: 2 },
  {
    by: "Grace",
    body: "The table reads well. Adding the launch post link once it's up.",
    reactions: 1,
  },
];

/** The blocks of a page whose marks still owe their write, since an insert carries none. */
type Marked = { id: BlockId; content: { text: string; marks: Mark[] } };

class Writer {
  readonly marked: Marked[] = [];
  /** How many blocks this writer placed: each one's key, unique in its page. */
  #placed = 0;
  readonly owner: { user: string; name: string };
  showcase: PageId | undefined;

  constructor(
    private readonly ctx: MutationCtx & Opener,
    owner: { user: string; name: string },
    private readonly image: { storageId: GenericId<"_storage">; size: number },
  ) {
    this.owner = owner;
  }

  async space(seed: (typeof SPACES)[number], at: number): Promise<void> {
    const { ctx } = this;
    const space = await ctx.db.insert("spaces", { kind: "shared" });
    await ctx.db.insert("members", { space, ...this.owner, role: "owner" });
    for (const person of PEOPLE)
      await ctx.db.insert("members", {
        space,
        user: sample(person.name),
        name: person.name,
        role: person.role,
      });
    await ctx.db.insert("names", { space, name: await ctx.open([], () => seed.name) });
    await this.pages(space, undefined, seed.pages, at);
  }

  private async pages(
    space: SpaceId,
    parent: PageId | undefined,
    outlines: Outline[],
    at: number,
  ): Promise<void> {
    let order: string | null = null;
    for (const [index, outline] of outlines.entries()) {
      const stamp = at - (index + 1) * 3_600_000;
      order = between(order, null);
      const id = await this.page(space, { parent, order }, outline, stamp, outline.blocks ?? []);
      if (outline.showcase === true) this.showcase = id;
      if (outline.trashed === true) {
        const trashedAt = stamp + DAY / 2;
        await this.ctx.db.patch(id, { trashedAt });
        await this.ctx.scheduler.runAfter(30 * DAY, internal.pages.expire, { id, trashedAt });
      }
      await this.pages(space, id, outline.pages ?? [], stamp);
    }
  }

  private async page(
    space: SpaceId,
    place: { parent: PageId | undefined; order: string },
    outline: { icon: string; title: string },
    at: number,
    drafts: Draft[],
  ): Promise<PageId> {
    const page = await this.ctx.db.insert("pages", {
      space,
      ...(place.parent === undefined ? {} : { parent: place.parent }),
      order: place.order,
      title: await this.ctx.open([], () => outline.title),
      text: outline.title,
      icon: outline.icon,
      updatedAt: at,
    });
    await this.ctx.db.insert("meta", { space, page, tags: [] });
    await this.blocks(space, page, undefined, drafts);
    return page;
  }

  private async blocks(
    space: SpaceId,
    page: PageId,
    parent: BlockId | undefined,
    drafts: Draft[],
  ): Promise<void> {
    let order: string | null = null;
    for (const draft of drafts) {
      order = between(order, null);
      const text = draft.text ?? "";
      const props =
        draft.image === true
          ? await this.attach(space, page)
          : { ...defaults(draft.type), ...draft.props };
      const id = await this.ctx.db.insert("blocks", {
        space,
        page,
        ...(parent === undefined ? {} : { parent }),
        order,
        ...(draft.children === undefined ? {} : { nested: true }),
        key: `${page}-${this.#placed++}`,
        type: draft.type,
        props: await this.ctx.open([], () => props),
        content: await this.ctx.open([], () => ({ text, marks: [] })),
        text,
        ...(draft.table === undefined ? {} : { table: draft.table }),
        seen: {},
      });
      if (draft.marks !== undefined)
        this.marked.push({ id, content: { text, marks: draft.marks } });
      if (draft.children !== undefined) await this.blocks(space, page, id, draft.children);
    }
  }

  private async attach(
    space: SpaceId,
    page: PageId,
  ): Promise<Record<string, string | number | boolean>> {
    const token = `seed-${page}`;
    await this.ctx.db.insert("files", {
      space,
      page,
      token,
      file: this.image.storageId,
    });
    return {
      backgroundColor: "default",
      caption: "The launch, week by week",
      height: IMAGE.height,
      name: IMAGE.name,
      previewWidth: IMAGE.width,
      showPreview: true,
      textAlignment: "left",
      url: attachmentPath(token),
      width: IMAGE.width,
    };
  }
}

/**
 * The workspace, then the marks, a later write than the blocks they mark
 * (docs/spec/fields/kinds.yaml, Rich), then the showcase page's savepoint, then an edit of the
 * page past it, so History has a state to restore: one transaction, the one that inserts the
 * shared spaces whose sealed fields it writes plain (docs/spec/fields/sealed.yaml, Rooted).
 */
export const workspace = replicated.internalMutation({
  args: {
    user: v.string(),
    name: v.string(),
    image: v.object({ storageId: v.id("_storage"), size: v.number() }),
  },
  returns: v.boolean(),
  handler: async (ctx, { user, name, image }) => {
    const owned = await ctx.db
      .query("members")
      .withIndex("by_user", (q) => q.eq("user", user))
      .first();
    if (owned !== null) return false;
    const writer = new Writer(ctx, { user, name }, image);
    const now = readTime();
    for (const [index, seed] of SPACES.entries()) await writer.space(seed, now - index * DAY);
    const page = writer.showcase;
    if (page === undefined) return true;
    const first = (
      await ctx.db
        .query("blocks")
        .withIndex("by_page_and_parent_and_order", (q) =>
          q.eq("page", page).eq("parent", undefined),
        )
        .first()
    )?._id;
    for (const [index, comment] of COMMENTS.entries()) {
      const showcase = await ctx.db.get(page);
      if (showcase === null) return true;
      await ctx.db.insert("comments", {
        space: showcase.space,
        page,
        ...(index === 0 && first !== undefined ? { block: first } : {}),
        author: sample(comment.by),
        name: comment.by,
        body: await ctx.open([], () => comment.body),
        reactions: comment.reactions,
      });
    }
    for (const { id, content } of writer.marked) await written(ctx, id, content);
    const created = await history.create(ctx, page);
    await save(ctx, page, created.revId);
    const meta = await ctx.db
      .query("meta")
      .withIndex("by_page", (q) => q.eq("page", page))
      .unique();
    if (meta !== null) await ctx.db.patch(meta._id, { tags: ["launch", "q1"] });
    const block = first === undefined ? null : await ctx.db.get(first);
    const content = block === null ? undefined : plainRich(block.content);
    if (block !== null && content !== undefined)
      await written(ctx, block._id, {
        text: `${content.text} Invites go out the week before.`,
        marks: content.marks,
      });
    return true;
  },
});

/** A block's text and marks written whole, its stamp and search copy with them. */
async function written(ctx: MutationCtx & Opener, id: BlockId, content: Rich): Promise<void> {
  const block = await ctx.db.get(id);
  if (block !== null)
    await ctx.db.patch(id, {
      content: await ctx.open([], () => content),
      ...copied(block, content),
    });
}

/**
 * `count` pages after the last top-level page of `space`, titled `Note <n>` from `from`, each with
 * the rows `pages.create` writes beside it, top-level or, given `parents`, under them in turn: the
 * scale harness's bulk seed, `count` sized by its caller to stay inside Convex's per-transaction
 * write limits.
 */
export const filled = replicated.internalMutation({
  args: {
    space: v.id("spaces"),
    from: v.number(),
    count: v.number(),
    parents: v.optional(v.array(v.id("pages"))),
  },
  returns: v.null(),
  handler: async (ctx, { space, from, count, parents = [] }) => {
    const last = await ctx.db
      .query("pages")
      .withIndex("by_space_and_parent_and_trashedAt_and_order", (q) =>
        q.eq("space", space).eq("parent", undefined).eq("trashedAt", undefined),
      )
      .order("desc")
      .first();
    let order = last?.order ?? null;
    for (let at = from; at < from + count; at++) {
      order = between(order, null);
      const title = await ctx.open([`Note ${at} ${"lorem ipsum ".repeat(3)}`], ([typed]) => typed);
      const parent = parents.length === 0 ? undefined : parents[at % parents.length];
      const page = await ctx.db.insert("pages", {
        space,
        ...(parent === undefined ? {} : { parent }),
        order,
        title,
        text: plainText(title) ?? "",
        updatedAt: readTime(),
      });
      await ctx.db.insert("meta", { space, page, tags: [] });
    }
    return null;
  },
});

/**
 * Ada locking `page`: a device that edited it offline, unaware, has its edit refused
 * when it reconnects and keeps it in History (`pages.lock`).
 */
export const lock = replicated.internalMutation({
  args: { page: v.id("pages"), locked: v.boolean() },
  returns: v.null(),
  handler: async (ctx, { page, locked }) => {
    const meta = await ctx.db
      .query("meta")
      .withIndex("by_page", (q) => q.eq("page", page))
      .unique();
    if (meta !== null) await ctx.db.patch(meta._id, { locked: locked || undefined });
    return null;
  },
});

/**
 * `count` paragraphs after the last block of `page` under the block keyed `under` (the top level
 * when absent), the `at`th keyed `<prefix><at>` and holding `text` with its number: the scale
 * harness's bulk seed of a long page or of one block's children, `count` sized by its caller to
 * stay inside Convex's per-transaction write limits.
 */
/** The block keyed `key`, or `null`. */
const keyed = (ctx: MutationCtx, key: string) =>
  ctx.db
    .query("blocks")
    .withIndex("by_key", (q) => q.eq("key", key))
    .unique();

/**
 * The block keyed `key` moved to the space `into` and back in one run, the way a run that undoes
 * its own move writes: the block ends where it started, with the room placement it started with
 * (docs/spec/sync/peers.yaml, Unframed).
 */
export const roundTrip = replicated.internalMutation({
  args: { key: v.string(), into: v.id("spaces") },
  returns: v.null(),
  handler: async (ctx, { key, into }) => {
    const block = await keyed(ctx, key);
    if (block === null) return null;
    await ctx.db.patch(block._id, { space: into });
    await ctx.db.patch(block._id, { space: block.space });
    return null;
  },
});

/**
 * The block keyed `key` given an order past Convex's 1 MiB document bound, which Convex refuses at
 * the patch and the run answers `EMBEDDED_INADMISSIBLE` `limitExceeded` in Convex's text
 * (docs/spec/runtime/limits/documents.yaml, Document).
 */
export const oversized = replicated.internalMutation({
  args: { key: v.string() },
  returns: v.null(),
  handler: async (ctx, { key }) => {
    const block = await keyed(ctx, key);
    if (block === null) return null;
    await ctx.db.patch(block._id, { order: "x".repeat(1_100_000) });
    return null;
  },
});

/**
 * The block keyed `key` given a field a handler built past one of Convex's value rules, which Convex
 * refuses at the patch and the run answers in its typed code (docs/spec/runtime/limits/documents.yaml,
 * Document): a field name past 1,024 characters, an array past 8,192 items or a value nested past
 * its bound `limitExceeded`, a name starting with `$`, even one spelling a bound's text, or holding a non-ASCII character
 * `EMBEDDED_INVALID_ARGUMENT`.
 */
export const malformed = replicated.internalMutation({
  args: {
    key: v.string(),
    kind: v.union(
      v.literal("long"),
      v.literal("dollar"),
      v.literal("posed"),
      v.literal("ascii"),
      v.literal("array"),
      v.literal("nested"),
    ),
  },
  returns: v.null(),
  handler: async (ctx, { key, kind }) => {
    const block = await keyed(ctx, key);
    if (block === null) return null;
    let nested: Value = 0;
    for (let depth = 0; depth < 70; depth += 1) nested = { n: nested };
    const fields: Record<string, Value> = {
      long: { ["k".repeat(1025)]: 1 },
      dollar: { $bad: 1 },
      posed: { "$Value is too large (": 1 },
      ascii: { "\u00e9": 1 },
      array: { a: Array.from({ length: 8193 }, () => 0) },
      nested: { n: nested },
    }[kind];
    await ctx.db.patch(block._id, fields);
    return null;
  },
});

export const appended = replicated.internalMutation({
  args: {
    page: v.id("pages"),
    from: v.number(),
    count: v.number(),
    prefix: v.string(),
    text: v.string(),
    under: v.optional(v.string()),
  },
  returns: v.null(),
  handler: async (ctx, { page, from, count, prefix, text, under }) => {
    const held = await ctx.db.get(page);
    if (held === null) return null;
    const parent =
      under === undefined
        ? undefined
        : (
            await ctx.db
              .query("blocks")
              .withIndex("by_key", (q) => q.eq("key", under))
              .unique()
          )?._id;
    let order =
      (
        await ctx.db
          .query("blocks")
          .withIndex("by_page_and_parent_and_order", (q) => q.eq("page", page).eq("parent", parent))
          .order("desc")
          .first()
      )?.order ?? null;
    for (let at = from; at < from + count; at++) {
      order = between(order, null);
      const typed = `Paragraph ${at}: ${text}`;
      await ctx.db.insert("blocks", {
        space: held.space,
        page,
        parent,
        order,
        key: `${prefix}${at}`,
        type: "paragraph",
        props: await ctx.open([], () => ({})),
        content: await ctx.open([], () => ({ text: typed, marks: [] })),
        text: typed,
        seen: {},
      });
    }
    return null;
  },
});
