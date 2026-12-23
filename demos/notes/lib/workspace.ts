import type { Opened, Sealed } from "@estifanos-sh/convex-embedded/values";
import type { FunctionReturnType } from "convex/server";

import type { api } from "../convex/_generated/api.ts";
import type { Id } from "../convex/_generated/dataModel.ts";
import type { Lock } from "./devices.ts";
import type { Props } from "./kinds.ts";
import type { Rich } from "./rich.ts";

/** One of the caller's spaces as `spaces:list` and `spaces:get` answer it: the membership, the space, its name. */
export type Space = Opened<FunctionReturnType<typeof api.spaces.list>>["page"][number];

/** A space as `spaces:get` answers it, with whether a `readers` row seats the caller in it. */
export type Seated = Pick<Opened<FunctionReturnType<typeof api.spaces.get>>, "space" | "seated">;

/** A page row as `pages:list`, `pages:search` and `pages:get` answer it, a private title opened. */
export type Page = Opened<FunctionReturnType<typeof api.pages.list>>["page"][number];

/** A page's last edit as `pages:edits` answers it beside `pages:list`'s row. */
export type Edit = FunctionReturnType<typeof api.pages.edits>["page"][number];

/** A block row as `blocks:search` answers it. */
export type Hit = Opened<FunctionReturnType<typeof api.blocks.search>>["page"][number];

/**
 * A page id as a link names it, opaque to the app (Convex's `Id`): `pages:get` refuses one that
 * names no row.
 */
function named<T extends "pages" | "spaces">(text: string): text is Id<T> {
  return text !== "";
}

/** The page id a link's text names, `undefined` for none. */
export function decodePageId(text: string | undefined): Id<"pages"> | undefined {
  return text !== undefined && named<"pages">(text) ? text : undefined;
}

/** The space id a link's text names, `undefined` for none. */
export function decodeSpaceId(text: string | undefined): Id<"spaces"> | undefined {
  return text !== undefined && named<"spaces">(text) ? text : undefined;
}

/**
 * The rows every list of the notes apps asks a page at a time, the editor's blocks as the sidebar's
 * pages: one number, so every page of every list costs alike. `tools/generate.ts` writes it into
 * the Swift and Android apps (`Lists.swift`, `Lists.kt`).
 */
export const PAGE = 64;

/** The icons a page can take, in the order every app's picker shows them. */
export const ICONS = [
  "📄",
  "📝",
  "📚",
  "🗂️",
  "📌",
  "💡",
  "✅",
  "🚀",
  "🎯",
  "🧭",
  "🗓️",
  "🔒",
  "🌱",
  "⭐",
  "🧪",
  "🎨",
] as const;

/** What the apps show in place of a sealed value this device holds no key to open. */
export const LOCKED = "🔒 Locked";

/**
 * A sealed field as an answer carries it: its plaintext, or `undefined` where this device holds
 * no key that opens it and the answer carries its envelope in place
 * (docs/spec/fields/sealed.yaml, Delivered).
 */
export function unsealed<T>(value: T | Sealed<T>): T | undefined {
  return value instanceof ArrayBuffer ? undefined : value;
}

/** A text a private row seals, or {@link LOCKED} where this device cannot open it. */
export function readable(value: string | Sealed<string>): string {
  return unsealed(value) ?? LOCKED;
}

/** A block's text and props. */
type Body = { readonly content: Rich; readonly props: Props };

/** A block's text and props, or {@link LOCKED} where this device cannot open them. */
export function body(row: {
  readonly content: Rich | Sealed<Rich>;
  readonly props: Props | Sealed<Props>;
}): Body {
  const content = unsealed(row.content);
  const props = unsealed(row.props);
  return content === undefined || props === undefined
    ? { content: { text: LOCKED, marks: [] }, props: {} }
    : { content, props };
}

/** A page's name. */
export function title(page: Pick<Page, "title">): string {
  return readable(page.title);
}

/** A page's name as a list or a heading shows it: a blank one reads "Untitled". */
export function pageTitle(page: Pick<Page, "title">): string {
  return title(page) || "Untitled";
}

/**
 * A space's name, `undefined` for a space with no name row. The name row comes in the same
 * `spaces:list` and `spaces:get` answer as the space, so this never stands in while one loads.
 */
export function spaceName(space: Space): string | undefined {
  return space.name === null ? undefined : readable(space.name.name);
}

/** A space's name as a title shows it: an unnamed or blank one reads "Untitled space". */
export function spaceTitle(space: Space): string {
  return spaceName(space) || "Untitled space";
}

/** Whether a space's name is sealed under a key this device does not hold. */
export function spaceLocked(space: Space): boolean {
  return space.name !== null && unsealed(space.name.name) === undefined;
}

/**
 * Whether this device's role writes in a space: an editor's or an owner's. A write that seals no
 * value, adds no member and removes none (an icon, a tag, a page's lock, a move, the trash, a role,
 * a link turned off) takes no key, so a locked device makes it too (docs/spec/fields/sealed.yaml,
 * Rooted).
 */
export function spaceWritable(space: Space): boolean {
  return space.member.role !== "viewer";
}

/**
 * Whether this device writes what a space seals, adds or removes a member there: its role writes
 * and its keys are not locked. A locked device takes no account as its own, so it trusts no
 * audience, a keyless one included, and seals to none and adds or removes no member there
 * (docs/spec/sync/keys.yaml, Approved, Trusted; docs/spec/fields/sealed.yaml, Rooted).
 */
export function spaceEditable(space: Space, lock: Lock): boolean {
  return spaceWritable(space) && lock.kind !== "locked";
}

/** A space's detail line: "Sealed · Locked · View only". */
export function spaceDetail(space: Space): string {
  return [
    space.space.kind === "private" ? "Sealed" : "Shared",
    ...(spaceLocked(space) ? ["Locked"] : []),
    ...(space.member.role === "viewer" ? ["View only"] : []),
  ].join(" · ");
}

/** Where a drag over a row would put the dragged page. */
export type Drop = "before" | "inside" | "after";

/** Where a drop puts a page: under `parent` after its sibling `after`, as `pages:move` takes it. */
export interface Place {
  readonly parent: Id<"pages"> | null;
  readonly after: Id<"pages"> | null;
}

/**
 * Where a drop `where` relative to `target` puts a page: before or after it among its siblings
 * (`previous` the sibling shown before it), or first inside it.
 */
export function place(
  target: Pick<Page, "_id" | "parent">,
  previous: Id<"pages"> | null,
  where: Drop,
): Place {
  if (where === "inside") return { parent: target._id, after: null };
  return { parent: target.parent ?? null, after: where === "after" ? target._id : previous };
}

/** A search result, grouped as the search screen shows them. */
export type Result =
  | { readonly kind: "page"; readonly page: Page }
  | { readonly kind: "text"; readonly hit: Hit; readonly snippet: Snippet };

/** One line of a block's text around the first match, the match marked by its offsets. */
export interface Snippet {
  readonly text: string;
  readonly from: number;
  readonly to: number;
}

/** How much text a snippet keeps on each side of its match. */
const CONTEXT = 40;

/** The line of `text` around the first word of `query` it holds, or its start. */
export function snippet(text: string, query: string): Snippet {
  const lower = text.toLowerCase();
  const words = query
    .toLowerCase()
    .split(/\s+/)
    .filter((word) => word !== "");
  const found = words.map((word) => lower.indexOf(word)).find((index) => index >= 0) ?? -1;
  if (found < 0) return { text: text.slice(0, 2 * CONTEXT), from: 0, to: 0 };
  const word = words.find((each) => lower.indexOf(each) === found) ?? "";
  const start = Math.max(0, found - CONTEXT);
  const end = Math.min(text.length, found + word.length + CONTEXT);
  return {
    text: (start > 0 ? "…" : "") + text.slice(start, end) + (end < text.length ? "…" : ""),
    from: found - start + (start > 0 ? 1 : 0),
    to: found - start + (start > 0 ? 1 : 0) + word.length,
  };
}

/**
 * A shared space's results: the pages whose title matched (`pages:search`), then each block whose
 * text matched (`blocks:search`) with its snippet, a trashed page's left out.
 */
export function results(titles: readonly Page[], hits: readonly Hit[], query: string): Result[] {
  return [
    ...titles
      .filter((page) => page.trashedAt === undefined)
      .map((page): Result => ({ kind: "page", page })),
    ...hits.map((hit): Result => ({ kind: "text", hit, snippet: snippet(hit.text, query) })),
  ];
}

/**
 * A private space's results: its titles are sealed, so no index of the deployment's matches them,
 * and the device matches the titles of the pages of `pages:list` loaded so far, never one it holds
 * sealed: each word of `query` a prefix of a word of the title. Its cost is the pages loaded.
 */
export function opened(pages: readonly Page[], query: string): Result[] {
  const words = query
    .toLowerCase()
    .split(/\s+/)
    .filter((word) => word !== "");
  if (words.length === 0) return [];
  return pages
    .filter((page) => {
      const name = unsealed<string>(page.title);
      if (page.trashedAt !== undefined || name === undefined) return false;
      const held = name.toLowerCase().split(/\s+/);
      return words.every((word) => held.some((each) => each.startsWith(word)));
    })
    .map((page): Result => ({ kind: "page", page }));
}
