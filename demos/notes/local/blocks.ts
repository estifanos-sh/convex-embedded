import { ConvexError, type GenericId, v, type Value } from "convex/values";

import { api } from "../convex/_generated/api.js";
import { local } from "../convex/_embedded/local.js";
import { cut, joined, stripped } from "../convex/lib/blocks.js";
import { mapped, marked, scalarAt, typed, type Mark, type Rich } from "../lib/rich.js";

// A private space's block editing in the Swift and Android demos: each action reads the block's
// plaintext, which only a member's device opens, computes with the text math `convex/blocks.ts`
// runs on a shared block (`convex/lib/blocks.ts`), and stores the result through a `blocks:sealed*`
// mutation, whose call seals it (docs/spec/fields/sealed.yaml, Call). A shared block's keystroke
// is one mutation; a private one's is this action's read and that mutation, which the head run
// decides. The web and Expo editors compute the value over the plaintext they show and call the
// mutation themselves, so the client keeps each write from its call.

type Plain = { content: Rich; props: Record<string, Value> };

const kindValidator = { type: v.string(), props: v.record(v.string(), v.any()) };

function decodeValue(input: unknown): Value | undefined {
  if (
    input === null ||
    typeof input === "string" ||
    typeof input === "number" ||
    typeof input === "boolean" ||
    typeof input === "bigint" ||
    input instanceof ArrayBuffer
  )
    return input;
  if (Array.isArray(input)) {
    const items: Value[] = [];
    for (const item of input) {
      const value = decodeValue(item);
      if (value === undefined) return undefined;
      items.push(value);
    }
    return items;
  }
  return typeof input === "object" ? decodeRecord(input) : undefined;
}

function decodeRecord(input: unknown): Record<string, Value> | undefined {
  if (typeof input !== "object" || input === null || Array.isArray(input)) return undefined;
  const record: Record<string, Value> = {};
  for (const [key, item] of Object.entries(input)) {
    const value = decodeValue(item);
    if (value === undefined) return undefined;
    record[key] = value;
  }
  return record;
}

function decodeMark(input: unknown): Mark | undefined {
  const mark = decodeRecord(input);
  const { from, to, key, value } = mark ?? {};
  return typeof from === "number" &&
    typeof to === "number" &&
    typeof key === "string" &&
    value !== undefined
    ? { from, to, key, value }
    : undefined;
}

/** A private block's opened value as `blocks:get` answers it, with its type and space. */
function decodeBlock(input: unknown): { space: string; type: string; value: Plain } | undefined {
  const block = decodeRecord(input);
  const sealed = decodeRecord(block?.sealed);
  const content = decodeRecord(sealed?.content);
  const props = decodeRecord(sealed?.props);
  const { space, type } = block ?? {};
  const text = content?.text;
  const marks = Array.isArray(content?.marks) ? content.marks.map(decodeMark) : undefined;
  if (
    typeof space !== "string" ||
    typeof type !== "string" ||
    typeof text !== "string" ||
    props === undefined ||
    marks === undefined
  )
    return undefined;
  const held = marks.filter((mark) => mark !== undefined);
  if (held.length !== marks.length) return undefined;
  return { space, type, value: { content: { text, marks: held }, props } };
}

/** The private block `id` of `space` and its opened value. */
async function opened(
  ctx: {
    runQuery: (query: typeof api.blocks.get, args: { id: GenericId<"blocks"> }) => Promise<unknown>;
  },
  space: GenericId<"spaces">,
  id: GenericId<"blocks">,
): Promise<{ type: string; value: Plain }> {
  const block = decodeBlock(await ctx.runQuery(api.blocks.get, { id }));
  if (block === undefined || block.space !== space)
    throw new ConvexError({ code: "NOT_SEALED", id });
  return block;
}

/** A keystroke: the block's text as the editor shows it, `base` the text it showed before. */
export const type = local.action({
  args: {
    space: v.id("spaces"),
    id: v.id("blocks"),
    text: v.string(),
    base: v.optional(v.string()),
  },
  returns: v.null(),
  handler: async (ctx, { space, id, text, base }) => {
    const { type: kind, value } = await opened(ctx, space, id);
    await ctx.runMutation(api.blocks.sealedWrite, {
      space,
      id,
      type: kind,
      sealed: { ...value, content: typed(value.content, base, text) },
    });
    return null;
  },
});

/**
 * A mark over the UTF-16 offsets `from` to `to` of `base`, the text the editor showed, or cleared
 * there on `null`: the offsets follow any change made since.
 */
export const mark = local.action({
  args: {
    space: v.id("spaces"),
    id: v.id("blocks"),
    from: v.number(),
    to: v.number(),
    key: v.string(),
    value: v.any(),
    base: v.optional(v.string()),
  },
  returns: v.null(),
  handler: async (ctx, { space, id, from, to, key, value: mark, base }) => {
    const { type: kind, value } = await opened(ctx, space, id);
    const { text, marks } = value.content;
    const [start, end] = [from, to].map((at) => scalarAt(text, mapped(text, base, at)));
    await ctx.runMutation(api.blocks.sealedWrite, {
      space,
      id,
      type: kind,
      sealed: {
        ...value,
        content: { text, marks: marked(marks, start ?? 0, end ?? 0, key, mark) },
      },
    });
    return null;
  },
});

/** A block's type and props: a heading's level, a to-do's `checked`. */
export const set = local.action({
  args: { space: v.id("spaces"), id: v.id("blocks"), ...kindValidator },
  returns: v.null(),
  handler: async (ctx, { space, id, type: kind, props }) => {
    const { value } = await opened(ctx, space, id);
    await ctx.runMutation(api.blocks.sealedWrite, {
      space,
      id,
      type: kind,
      sealed: { ...value, props },
    });
    return null;
  },
});

/** A markdown shortcut or a slash command, as `blocks:convert` makes one of a shared block. */
export const convert = local.action({
  args: { space: v.id("spaces"), id: v.id("blocks"), ...kindValidator, strip: v.string() },
  returns: v.null(),
  handler: async (ctx, { space, id, type: kind, props, strip }) => {
    const { value } = await opened(ctx, space, id);
    await ctx.runMutation(api.blocks.sealedWrite, {
      space,
      id,
      type: kind,
      sealed: { content: stripped(value.content, strip) ?? value.content, props },
    });
    return null;
  },
});

/**
 * Enter at the UTF-16 offset `at` of `base`: the block keeps the text before it, and a new
 * sibling of `next`'s type holds the rest with its marks. Answers the new block's id.
 */
export const split = local.action({
  args: {
    space: v.id("spaces"),
    id: v.id("blocks"),
    at: v.number(),
    next: v.object(kindValidator),
    base: v.optional(v.string()),
  },
  returns: v.string(),
  handler: async (ctx, { space, id, at, next, base }) => {
    const { value } = await opened(ctx, space, id);
    const { head, tail } = cut(value.content, at, base);
    const created = await ctx.runMutation(api.blocks.sealedSplit, {
      space,
      id,
      type: next.type,
      head: { ...value, content: head },
      tail: { content: tail, props: next.props },
    });
    if (typeof created !== "string") throw new ConvexError({ code: "NOT_SPLIT", id });
    return created;
  },
});

/** Backspace at a block's start: its text joins the end of `into`'s. */
export const merge = local.action({
  args: { space: v.id("spaces"), id: v.id("blocks"), into: v.id("blocks") },
  returns: v.null(),
  handler: async (ctx, { space, id, into }) => {
    const block = await opened(ctx, space, id);
    const target = await opened(ctx, space, into);
    await ctx.runMutation(api.blocks.sealedMerge, {
      space,
      id,
      into,
      sealed: { ...target.value, content: joined(target.value.content, block.value.content) },
    });
    return null;
  },
});
