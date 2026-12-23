import type { OptimisticLocalStore } from "convex/browser";
import type { FunctionReturnType } from "convex/server";

import { cut, joined, stripped } from "../convex/lib/blocks.ts";
import { between } from "../convex/lib/order.ts";
import { api } from "../convex/_generated/api.ts";
import type { Id, TableNames } from "../convex/_generated/dataModel.ts";
import type { Props } from "./kinds.ts";
import { unsealed } from "./workspace.ts";

// The optimistic updates of a page's structural block writes (docs/spec/mutations/optimistic.yaml,
// Plain): each lays its mutation's rows over the `pages:blocks` pages of the levels it changes as
// the call is made, so the editor shows the block and takes the caret before the device's run
// answers. Every write names its block by the key it was made under (`convex/schema.ts`, blocks); a
// new block's row stands under an id this file mints from its key, and an order `between` its
// neighbours as this device holds them, until the run lands the row with the order it chose.

type BlockId = Id<"blocks">;
type BlockRow = FunctionReturnType<typeof api.pages.blocks>["page"][number];

/** What begins the id a new row's optimistic copy stands under until its run lands it. */
export const OPTIMISTIC = "optimistic:";

/** The id a new row's optimistic copy stands under until its run lands it: never sent anywhere. */
function minted<Table extends TableNames>(key: string): Id<Table> | undefined {
  const id = `${OPTIMISTIC}${key}`;
  return named<Table>(id) ? id : undefined;
}

function named<Table extends TableNames>(id: string): id is Id<Table> {
  return id.startsWith(OPTIMISTIC);
}

/** `page`'s block rows as each held `pages:blocks` page holds them, edited by `edit` and laid again. */
function rows(
  store: OptimisticLocalStore,
  page: Id<"pages">,
  edit: (rows: readonly BlockRow[]) => BlockRow[],
): void {
  for (const { args, value } of store.getAllQueries(api.pages.blocks))
    if (args.id === page && value !== undefined)
      store.setQuery(api.pages.blocks, args, { ...value, page: edit(value.page) });
}

/** The row keyed `key` among `page`'s held block rows. */
function row(store: OptimisticLocalStore, page: Id<"pages">, key: string) {
  for (const { args, value } of store.getAllQueries(api.pages.blocks))
    if (args.id === page) {
      const found = value?.page.find((each: BlockRow) => each.key === key);
      if (found !== undefined) return found;
    }
  return undefined;
}

/**
 * `made` placed in `parent`'s level of `page` (the body's when undefined) after `after`, first when
 * null, last when `"end"`, in whichever held page of the level holds that place, each with an
 * order between its neighbours there.
 */
function placed(
  store: OptimisticLocalStore,
  page: Id<"pages">,
  parent: BlockId | undefined,
  after: { readonly _id: BlockId } | null | "end",
  made: readonly BlockRow[],
): void {
  for (const { args, value } of store.getAllQueries(api.pages.blocks)) {
    if (args.id !== page || (args.parent ?? undefined) !== parent || value === undefined) continue;
    const at =
      after === "end"
        ? value.isDone
          ? value.page.length
          : -1
        : after === null
          ? args.paginationOpts.cursor === null
            ? 0
            : -1
          : value.page.findIndex((each: BlockRow) => each._id === after._id) + 1 || -1;
    if (at < 0) continue;
    let low = value.page[at - 1]?.order ?? null;
    const high = value.page[at]?.order ?? null;
    const laid = made.map((each) => {
      low = between(low, high);
      return { ...each, order: low };
    });
    store.setQuery(api.pages.blocks, args, {
      ...value,
      page: [...value.page.slice(0, at), ...laid, ...value.page.slice(at)],
    });
    return;
  }
}

/** `id` has a block under it, as the write that gives it one sets. */
function nest(store: OptimisticLocalStore, page: Id<"pages">, id: BlockId | undefined): void {
  if (id !== undefined)
    rows(store, page, (held) =>
      held.map((each) =>
        each._id === id && each.nested !== true ? { ...each, nested: true } : each,
      ),
    );
}

/** A new block's row, as its insert writes it, its order laid by {@link placed}. */
function made(
  from: { space: Id<"spaces">; page: Id<"pages">; _creationTime: number },
  parent: BlockId | undefined,
  key: string,
  type: string,
  props: Props,
  text: string,
) {
  const id = minted<"blocks">(key);
  if (id === undefined) return undefined;
  return {
    _id: id,
    _creationTime: from._creationTime,
    space: from.space,
    page: from.page,
    ...(parent === undefined ? {} : { parent }),
    order: "",
    key,
    type,
    props,
    content: { text, marks: [] },
    text,
    seen: {},
  } satisfies BlockRow;
}

/** `blocks:insert`: a block of `text` under `parent` after `after`. */
export function inserted(
  space: Id<"spaces">,
  page: Id<"pages">,
  parent: string | null,
  after: string | null,
  key: string,
  type: string,
  props: Props,
  text: string,
) {
  return (store: OptimisticLocalStore): void => {
    const above = parent === null ? undefined : row(store, page, parent);
    const before = after === null ? undefined : row(store, page, after);
    if ((parent !== null && above === undefined) || (after !== null && before === undefined))
      return;
    const under = above?._id;
    const block = made({ space, page, _creationTime: 0 }, under, key, type, props, text);
    if (block === undefined) return;
    placed(store, page, under, before ?? null, [block]);
    nest(store, page, under);
  };
}

/**
 * `blocks:split`: the block keyed `from` keeps its text before `at` of `base`, a block after it
 * takes the rest.
 */
export function parted(
  page: Id<"pages">,
  from: string,
  at: number,
  key: string,
  type: string,
  props: Props,
  base: string,
) {
  return (store: OptimisticLocalStore): void => {
    const source = row(store, page, from);
    const content = source === undefined ? undefined : unsealed(source.content);
    if (source === undefined || content === undefined) return;
    const { head, tail } = cut(content, at, base);
    const block = made(source, source.parent, key, type, props, tail.text);
    if (block === undefined) return;
    rows(store, page, (held) =>
      held.map((each) =>
        each._id === source._id ? { ...each, content: head, text: head.text } : each,
      ),
    );
    placed(store, page, source.parent, source, [block]);
  };
}

/**
 * `blocks:merge`: `from`'s text joins the end of `to`'s, its children follow `to`'s (in its
 * place when it was one of them), and it leaves the page.
 */
export function merged(page: Id<"pages">, from: string, to: string) {
  return (store: OptimisticLocalStore): void => {
    const block = row(store, page, from);
    const target = row(store, page, to);
    const taken = block === undefined ? undefined : unsealed(block.content);
    const kept = target === undefined ? undefined : unsealed(target.content);
    if (block === undefined || target === undefined || taken === undefined || kept === undefined)
      return;
    const id = block._id;
    const into = target._id;
    const content = joined(kept, taken);
    const left: BlockRow[] = [];
    for (const { args, value } of store.getAllQueries(api.pages.blocks))
      if (args.id === page && args.parent === id && value !== undefined) left.push(...value.page);
    left.sort((one, other) => (one.order < other.order ? -1 : 1));
    const moved = left.map((child) => ({ ...child, parent: into }));
    const gone = new Set([id, ...left.map((child) => child._id)]);
    if (moved.length > 0) placed(store, page, into, block.parent === into ? block : "end", moved);
    rows(store, page, (held) =>
      held
        .filter((each) => each._id !== id && !(each.parent === id && gone.has(each._id)))
        .map((each) => (each._id === into ? { ...each, content, text: content.text } : each)),
    );
    if (moved.length > 0) nest(store, page, into);
  };
}

/**
 * `blocks:convert`: the block keyed `key` becomes `type` with `props`, `strip` leaving the start of
 * its text.
 */
export function converted(
  page: Id<"pages">,
  key: string,
  type: string,
  props: Props,
  strip: string,
) {
  return (store: OptimisticLocalStore): void => {
    const block = row(store, page, key);
    const current = block === undefined ? undefined : unsealed(block.content);
    if (block === undefined || current === undefined) return;
    const id = block._id;
    const content = stripped(current, strip) ?? current;
    rows(store, page, (held) =>
      held.map((each) =>
        each._id === id ? { ...each, type, props, content, text: content.text } : each,
      ),
    );
  };
}
