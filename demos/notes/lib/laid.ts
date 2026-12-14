import type { OptimisticLocalStore } from "convex/browser";
import type { FunctionReturnType } from "convex/server";

import { cut, joined, stripped } from "../convex/lib/blocks.ts";
import { api } from "../convex/_generated/api.ts";
import type { Id, TableNames } from "../convex/_generated/dataModel.ts";
import type { Props } from "./kinds.ts";
import { unsealed } from "./workspace.ts";

// The optimistic updates of a page's structural block writes (docs/spec/mutations/optimistic.yaml,
// Plain): each lays its mutation's rows over `pages:outline` and `pages:blocks` as the call is made,
// so the editor shows the block and takes the caret before the device's run answers. Every write
// names its block by the key it was made under (`convex/schema.ts`, blocks); a new block's row
// stands under an id this file mints from its key until the run lands the row.

type BlockId = Id<"blocks">;
type BlockRow = FunctionReturnType<typeof api.pages.blocks>["page"][number];
type OrderRow = FunctionReturnType<typeof api.pages.outline>[number];

/** The id a new row's optimistic copy stands under until its run lands it: never sent anywhere. */
function minted<Table extends TableNames>(key: string): Id<Table> | undefined {
  const id = `optimistic:${key}`;
  return named<Table>(id) ? id : undefined;
}

function named<Table extends TableNames>(id: string): id is Id<Table> {
  return id.startsWith("optimistic:");
}

/** `page`'s block rows as each `pages:blocks` page holds them, edited by `edit` and laid again. */
function rows(
  store: OptimisticLocalStore,
  page: Id<"pages">,
  edit: (rows: readonly BlockRow[], last: boolean) => BlockRow[],
): void {
  const pages = store
    .getAllQueries(api.pages.blocks)
    .filter((each) => each.args.id === page && each.value !== undefined);
  for (const [at, { args, value }] of pages.entries())
    if (value !== undefined)
      store.setQuery(api.pages.blocks, args, {
        ...value,
        page: edit(value.page, at === pages.length - 1),
      });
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

/** `page`'s orders, edited by `edit` and laid again, when the outline is held. */
function orders(
  store: OptimisticLocalStore,
  page: Id<"pages">,
  edit: (orders: readonly OrderRow[]) => OrderRow[],
): void {
  const held = store.getQuery(api.pages.outline, { id: page });
  if (held !== undefined) store.setQuery(api.pages.outline, { id: page }, edit(held));
}

/** `id` placed after `after` (first when null) in the order of `parent`'s children. */
function within(
  held: readonly OrderRow[],
  row: { space: Id<"spaces">; page: Id<"pages"> },
  parent: BlockId | undefined,
  id: BlockId,
  after: BlockId | null,
): OrderRow[] {
  const at = held.findIndex((order) => order.parent === parent);
  const order = held[at];
  const fresh = minted<"orders">(id);
  if (order === undefined)
    return fresh === undefined
      ? [...held]
      : [
          ...held,
          {
            _id: fresh,
            _creationTime: 0,
            space: row.space,
            page: row.page,
            ...(parent === undefined ? {} : { parent }),
            blocks: [id],
          },
        ];
  const index = after === null ? 0 : order.blocks.indexOf(after) + 1;
  const blocks = [...order.blocks.slice(0, index), id, ...order.blocks.slice(index)];
  return held.map((each, place) => (place === at ? { ...each, blocks } : each));
}

/** A new block's row, as its insert writes it. */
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
    rows(store, page, (held, last) => (last ? [...held, block] : [...held]));
    orders(store, page, (held) => within(held, block, under, block._id, before?._id ?? null));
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
    rows(store, page, (held, last) => [
      ...held.map((each) =>
        each._id === source._id ? { ...each, content: head, text: head.text } : each,
      ),
      ...(last ? [block] : []),
    ]);
    orders(store, page, (held) => within(held, source, source.parent, block._id, source._id));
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
    rows(store, page, (held) =>
      held
        .filter((each) => each._id !== id)
        .map((each) => (each._id === into ? { ...each, content, text: content.text } : each)),
    );
    orders(store, page, (held) => {
      const left = held.find((order) => order.parent === id)?.blocks ?? [];
      const rest = held.filter((order) => order.parent !== id);
      const own = rest.find((order) => order.parent === into);
      const fresh = minted<"orders">(into);
      const placed =
        own === undefined && left.length > 0 && fresh !== undefined
          ? [
              ...rest,
              {
                _id: fresh,
                _creationTime: 0,
                space: block.space,
                page,
                parent: into,
                blocks: [],
              },
            ]
          : rest;
      return placed.map((order) => {
        if (order.parent === into) {
          const at = order.blocks.indexOf(id);
          return {
            ...order,
            blocks:
              at >= 0
                ? [...order.blocks.slice(0, at), ...left, ...order.blocks.slice(at + 1)]
                : [...order.blocks, ...left],
          };
        }
        return order.parent === block.parent
          ? { ...order, blocks: order.blocks.filter((each: BlockId) => each !== id) }
          : order;
      });
    });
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
