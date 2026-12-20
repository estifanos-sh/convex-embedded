import { type GenericId, v } from "convex/values";

import { internal } from "./_generated/api";
import { replicated, revisions, type MutationCtx } from "./_embedded/samples";
import type { Role } from "./lib/access";
import { attachmentPath } from "./lib/attachments";
import { copied, plainRich, plainText } from "./lib/blocks";
import { between } from "./lib/order";
import { save } from "./lib/saved";
import { read as readTime } from "./time";
import { defaults } from "../lib/kinds";
import { sealedComment, sealedName, sealedProps, sealedRich, sealedTitle } from "./schema";

// The workspace a person would have made, which the harnesses that drive the apps and take their
// screenshots start from: two shared spaces with members, a tree three deep, a page with every
// block kind, comments, a savepoint and a trashed page. It is written from the command line,
// `convex run seed:run '{"name":"robel"}'` once `robel` signed up, never from a screen. Ada and
// Grace are members no one signs in as. Each sealed field is written through a mutation whose
// argument takes it plain, which a shared space holds plain (docs/spec/fields/sealed.yaml, Call). A
// private space's titles and blocks are sealed by its members' devices, which the deployment cannot
// do: a device's harness makes that space, and the refused edit History shows is a device's own
// (`lock`).

type PageId = GenericId<"pages">;
type SpaceId = GenericId<"spaces">;
type BlockId = GenericId<"blocks">;
type Mark = { from: number; to: number; key: string; value: string | boolean };

const history = revisions("pages");

/** The page's top-level order. */
async function top(ctx: MutationCtx, page: PageId) {
  return await ctx.db
    .query("orders")
    .withIndex("by_page_and_parent", (q) => q.eq("page", page).eq("parent", undefined))
    .first();
}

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
  table?: { rows: { cells: string[] }[] };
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
    table: {
      rows: [
        { cells: ["Milestone", "Owner", "Date"] },
        { cells: ["Feature freeze", "Ada", "Feb 24"] },
        { cells: ["Private beta", "Robel", "Mar 3"] },
        { cells: ["Public launch", "Grace", "Apr 14"] },
      ],
    },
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
    private readonly ctx: MutationCtx,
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
    await ctx.runMutation(internal.samples.named, { space, name: seed.name });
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
    const page = await this.ctx.runMutation(internal.samples.paged, {
      space,
      ...place,
      title: outline.title,
      icon: outline.icon,
      updatedAt: at,
    });
    await this.ctx.db.insert("meta", { space, page, tags: [] });
    await this.ctx.db.insert("orders", {
      space,
      page,
      blocks: await this.blocks(space, page, undefined, drafts),
    });
    return page;
  }

  private async blocks(
    space: SpaceId,
    page: PageId,
    parent: BlockId | undefined,
    drafts: Draft[],
  ): Promise<BlockId[]> {
    const ids: BlockId[] = [];
    for (const draft of drafts) {
      const text = draft.text ?? "";
      const id = await this.ctx.runMutation(internal.samples.placed, {
        space,
        page,
        ...(parent === undefined ? {} : { parent }),
        key: `${page}-${this.#placed++}`,
        type: draft.type,
        props:
          draft.image === true
            ? await this.attach(space, page)
            : { ...defaults(draft.type), ...draft.props },
        content: { text, marks: [] },
        text,
        ...(draft.table === undefined ? {} : { table: draft.table }),
      });
      if (draft.marks !== undefined)
        this.marked.push({ id, content: { text, marks: draft.marks } });
      if (draft.children !== undefined)
        await this.ctx.db.insert("orders", {
          space,
          page,
          parent: id,
          ...(parent === undefined ? {} : { above: parent }),
          blocks: await this.blocks(space, page, id, draft.children),
        });
      ids.push(id);
    }
    return ids;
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

const marksValidator = v.array(
  v.object({
    id: v.id("blocks"),
    content: v.object({
      text: v.string(),
      marks: v.array(
        v.object({
          from: v.number(),
          to: v.number(),
          key: v.string(),
          value: v.union(v.string(), v.boolean()),
        }),
      ),
    }),
  }),
);

export const workspace = replicated.internalMutation({
  args: {
    user: v.string(),
    name: v.string(),
    image: v.object({ storageId: v.id("_storage"), size: v.number() }),
  },
  returns: v.union(v.object({ page: v.id("pages"), marked: marksValidator }), v.null()),
  handler: async (ctx, { user, name, image }) => {
    const owned = await ctx.db
      .query("members")
      .withIndex("by_user", (q) => q.eq("user", user))
      .first();
    if (owned !== null) return null;
    const writer = new Writer(ctx, { user, name }, image);
    const now = readTime();
    for (const [index, seed] of SPACES.entries()) await writer.space(seed, now - index * DAY);
    if (writer.showcase === undefined) return null;
    const first = (await top(ctx, writer.showcase))?.blocks[0];
    for (const [index, comment] of COMMENTS.entries()) {
      const page = await ctx.db.get(writer.showcase);
      if (page === null) return null;
      await ctx.runMutation(internal.samples.commented, {
        space: page.space,
        page: page._id,
        ...(index === 0 && first !== undefined ? { block: first } : {}),
        author: sample(comment.by),
        name: comment.by,
        body: comment.body,
        reactions: comment.reactions,
      });
    }
    return { page: writer.showcase, marked: writer.marked };
  },
});

/**
 * Writes the marks, then takes the showcase page's savepoint, then edits the page past it, so
 * History has a state to restore.
 */
export const finish = replicated.internalMutation({
  args: { page: v.id("pages"), marked: marksValidator },
  returns: v.null(),
  handler: async (ctx, { page, marked }) => {
    const space = (await ctx.db.get(page))?.space;
    if (space === undefined) return null;
    for (const { id, content } of marked) {
      await ctx.runMutation(internal.samples.written, { space, id, content });
    }
    const created = await history.create(ctx, page);
    await save(ctx, page, created.revId);
    const meta = await ctx.db
      .query("meta")
      .withIndex("by_page", (q) => q.eq("page", page))
      .unique();
    if (meta !== null) await ctx.db.patch(meta._id, { tags: ["launch", "q1"] });
    const first = (await top(ctx, page))?.blocks[0];
    const block = first === undefined ? null : await ctx.db.get(first);
    const content = block === null ? undefined : plainRich(block.content);
    if (block !== null && content !== undefined)
      await ctx.runMutation(internal.samples.written, {
        space,
        id: block._id,
        content: { text: `${content.text} Invites go out the week before.`, marks: content.marks },
      });
    return null;
  },
});

/** A space's name row. */
export const named = replicated.internalMutation({
  args: { space: v.id("spaces"), name: sealedName },
  returns: v.null(),
  handler: async (ctx, { space, name }) => {
    await ctx.db.insert("names", { space, name });
    return null;
  },
});

/** A page's row, its search copy beside its title. */
export const paged = replicated.internalMutation({
  args: {
    space: v.id("spaces"),
    parent: v.optional(v.id("pages")),
    order: v.string(),
    title: sealedTitle,
    icon: v.string(),
    updatedAt: v.number(),
  },
  returns: v.id("pages"),
  handler: async (ctx, { space, parent, order, title, icon, updatedAt }) => {
    const named = await ctx.open([title], ([typed]) => typed);
    return await ctx.db.insert("pages", {
      space,
      ...(parent === undefined ? {} : { parent }),
      order,
      title: named,
      text: plainText(named) ?? "",
      icon,
      updatedAt,
    });
  },
});

/** A block's row, its search copy beside its text. */
export const placed = replicated.internalMutation({
  args: {
    space: v.id("spaces"),
    page: v.id("pages"),
    parent: v.optional(v.id("blocks")),
    key: v.string(),
    type: v.string(),
    props: sealedProps,
    content: sealedRich,
    text: v.string(),
    table: v.optional(v.any()),
  },
  returns: v.id("blocks"),
  handler: async (ctx, block) => await ctx.db.insert("blocks", { ...block, seen: {} }),
});

/** A comment's row. */
export const commented = replicated.internalMutation({
  args: {
    space: v.id("spaces"),
    page: v.id("pages"),
    block: v.optional(v.id("blocks")),
    author: v.string(),
    name: v.string(),
    body: sealedComment,
    reactions: v.number(),
  },
  returns: v.null(),
  handler: async (ctx, comment) => {
    await ctx.db.insert("comments", comment);
    return null;
  },
});

/** A block's text and marks written whole, its stamp and search copy with them. */
export const written = replicated.internalMutation({
  args: { space: v.id("spaces"), id: v.id("blocks"), content: sealedRich },
  returns: v.null(),
  handler: async (ctx, { id, content }) => {
    const block = await ctx.db.get(id);
    const next = await ctx.open([content], ([written]) => written);
    if (block !== null)
      await ctx.db.patch(id, { content: next, ...copied(block, plainRich(next)) });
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
