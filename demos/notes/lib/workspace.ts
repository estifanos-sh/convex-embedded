import type { Opened, Sealed } from "@estifanos-sh/convex-embedded/values";
import type { FunctionReturnType } from "convex/server";

import type { api } from "../convex/_generated/api.ts";
import type { Id } from "../convex/_generated/dataModel.ts";
import type { Props } from "./kinds.ts";
import type { Rich } from "./rich.ts";

/** One of the caller's spaces as `spaces:list` answers it: the membership, the space, its name. */
export type Space = Opened<FunctionReturnType<typeof api.spaces.list>>[number];

/** A page row as `pages:list`, `pages:search` and `pages:get` answer it, a private title opened. */
export type Page = Opened<FunctionReturnType<typeof api.pages.list>>[number];

/** A block row as `blocks:search` answers it. */
export type Hit = Opened<FunctionReturnType<typeof api.blocks.search>>["page"][number];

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

/** A space's detail line: "Sealed · Locked · View only · 3 pages", the count once it is known. */
export function spaceDetail(space: Space, count: number | undefined): string {
  return [
    space.space.kind === "private" ? "Sealed" : "Shared",
    ...(spaceLocked(space) ? ["Locked"] : []),
    ...(space.member.role === "viewer" ? ["View only"] : []),
    ...(count === undefined || count === 0 ? [] : [count === 1 ? "1 page" : `${count} pages`]),
  ].join(" · ");
}

/** One visible row of a space's page tree, as the sidebar draws it. */
export interface Row {
  readonly page: Id<"pages">;
  /** The page row once a page of `pages:list` delivered it; the tree may name it first. */
  readonly row?: Page;
  readonly depth: number;
  readonly parent: Id<"pages"> | null;
  readonly children: boolean;
}

/** Where a drag over a row would put the dragged page. */
export type Drop = "before" | "inside" | "after";

/**
 * A space's page tree as the sidebar shows it: the space row's `pages` tree in pre-order joined
 * to the page rows loaded so far, a trashed page hiding with its subpages. Built whole from one
 * answer of each, in one pass over the nodes.
 */
export class Tree {
  readonly rows: readonly Row[];
  readonly #nodes: readonly { readonly page: Id<"pages">; readonly parent: Id<"pages"> | null }[];

  /**
   * @param nodes The space's `pages` tree as the space row holds it.
   * @param pages The page rows loaded so far, by id.
   * @param collapsed The pages whose subpages the sidebar hides.
   */
  constructor(
    nodes: readonly {
      readonly _id?: string;
      readonly parent?: string | number;
      readonly page: Id<"pages">;
    }[],
    pages: ReadonlyMap<Id<"pages">, Page>,
    collapsed: ReadonlySet<Id<"pages">>,
  ) {
    const byKey = new Map<string, Id<"pages">>();
    for (const node of nodes) if (node._id !== undefined) byKey.set(node._id, node.page);
    this.#nodes = nodes.map((node) => ({
      page: node.page,
      parent: typeof node.parent === "string" ? (byKey.get(node.parent) ?? null) : null,
    }));
    const parents = new Set(
      this.#nodes.flatMap((node) => (node.parent === null ? [] : [node.parent])),
    );
    const depth = new Map<Id<"pages">, number>();
    const hidden = new Set<Id<"pages">>();
    const rows: Row[] = [];
    for (const node of this.#nodes) {
      const row = pages.get(node.page);
      const level = node.parent === null ? 0 : (depth.get(node.parent) ?? 0) + 1;
      depth.set(node.page, level);
      const under = node.parent !== null && hidden.has(node.parent);
      if (under || row?.trashedAt !== undefined) {
        hidden.add(node.page);
        continue;
      }
      if (collapsed.has(node.page)) hidden.add(node.page);
      rows.push({
        page: node.page,
        row,
        depth: level,
        parent: node.parent,
        children: parents.has(node.page),
      });
    }
    this.rows = rows;
  }

  /**
   * The `pages:move` arguments that put `page` `where` relative to `target`: before or after it
   * among its siblings, or last inside it; `undefined` when the drop would put a page inside itself.
   */
  moved(
    page: Id<"pages">,
    target: Id<"pages">,
    where: Drop,
  ): { parent: Id<"pages"> | null; after: Id<"pages"> | null } | undefined {
    if (page === target || this.#beneath(page, target)) return undefined;
    const at = this.#nodes.find((node) => node.page === target);
    if (at === undefined) return undefined;
    const parent = where === "inside" ? target : at.parent;
    const siblings = this.#nodes
      .filter((node) => node.parent === parent && node.page !== page)
      .map((node) => node.page);
    if (where === "inside") return { parent, after: siblings.at(-1) ?? null };
    if (where === "after") return { parent, after: target };
    const index = siblings.indexOf(target);
    return { parent, after: index > 0 ? (siblings[index - 1] ?? null) : null };
  }

  /** Whether `page` lies beneath `ancestor`. */
  #beneath(ancestor: Id<"pages">, page: Id<"pages">): boolean {
    const parents = new Map(this.#nodes.map((node) => [node.page, node.parent]));
    for (let at = parents.get(page) ?? null; at !== null; at = parents.get(at) ?? null)
      if (at === ancestor) return true;
    return false;
  }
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
 * and the device matches the titles it opened, never one it holds sealed: each word of `query` a prefix of a word of the
 * title. Its cost is the space's page count.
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

/**
 * The pages above `page` in a space's tree, the topmost first, as a breadcrumb names them; empty
 * for a top-level page or one the tree does not hold.
 */
export function ancestors(
  nodes: readonly {
    readonly _id?: string;
    readonly parent?: string | number;
    readonly page: Id<"pages">;
  }[],
  page: Id<"pages">,
): Id<"pages">[] {
  const byKey = new Map<string, (typeof nodes)[number]>();
  for (const node of nodes) if (node._id !== undefined) byKey.set(node._id, node);
  const chain: Id<"pages">[] = [];
  let at = nodes.find((node) => node.page === page);
  const seen = new Set<string>();
  while (at !== undefined && typeof at.parent === "string" && !seen.has(at.parent)) {
    seen.add(at.parent);
    at = byKey.get(at.parent);
    if (at !== undefined) chain.unshift(at.page);
  }
  return chain;
}
