import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { holds, toggle } from "$local/pins";
import { usePaginatedQuery, useQuery } from "convex/react";
import { Fragment, useCallback, useEffect, useState } from "react";
import { Pressable, StyleSheet } from "react-native";

import { client, menus, navigator, failures } from "./client";
import { createPage, named } from "./commands";
import { PAGE, spaceTitle } from "../../lib/workspace";
import { type Failure } from "../../lib/failure";
import { Icon } from "./icon";
import { Pushed } from "./screens";
import { icon, layout, space as spacing, usePalette, useWide } from "./theme";
import { Banner, Cell, Empty, IconButton, Loading, Row, Rule } from "./ui";

import { place, type Page, type Place, type Seated, type Space } from "../../lib/workspace";

/**
 * One space (§8.2 Sidebar, a space's tree): its pages as a tree, a page's subpages shown until its
 * chevron folds them, Share and a new page in the bar. A long press moves, favorites or trashes.
 */
export function SpaceScreen({ screen, space }: { screen: string; space: Id<"spaces"> }) {
  const held = useQuery(api.spaces.get, { id: space });
  return (
    <>
      {held === undefined ? (
        <Pushed screen={screen} title="">
          <Loading />
        </Pushed>
      ) : (
        <Opened screen={screen} space={held} />
      )}
    </>
  );
}

/** Seats the caller in a space `spaces:get` answers them unseated in, as it opens (`spaces.ts`, `seat`). */
export function useSeat(space: Seated | undefined, fail: (error: unknown) => void): void {
  const unseated = space?.seated === false ? space.space._id : undefined;
  useEffect(() => {
    if (unseated !== undefined) client.mutation(api.spaces.seat, { space: unseated }).catch(fail);
  }, [unseated, fail]);
}

function Opened({ screen, space }: { screen: string; space: Space & Seated }) {
  const wide = useWide();
  const name = spaceTitle(space);
  const editor = space.member.role !== "viewer";
  const [failure, setFailure] = useState<Failure | null>(null);
  const unseated = useCallback((error: unknown) => setFailure(failures.decode(error)), []);
  useSeat(space, unseated);
  const level = useLevel(space, null, top, setFailure);
  const loading = level.status === "LoadingFirstPage";
  const empty = level.results.length === 0 && level.status === "Exhausted";
  return (
    <Pushed
      actions={
        <>
          <IconButton
            glyph="share"
            label="Share"
            onPress={() => navigator.push({ kind: "share", space: space.space._id })}
          />
          {editor ? (
            <IconButton
              glyph="compose"
              label="New page"
              onPress={() =>
                void createPage(space, null, wide).catch((error: unknown) =>
                  setFailure(failures.decode(error)),
                )
              }
            />
          ) : null}
        </>
      }
      list={{
        data: level.results,
        keyExtractor: (page) => page._id,
        renderItem: ({ item, index }) => (
          <Cell first={index === 0} last={index === level.results.length - 1}>
            {level.row(item, index)}
          </Cell>
        ),
        ItemSeparatorComponent: Rule,
        ...(level.status === "LoadingMore" ? { ListFooterComponent: <Loading /> } : {}),
        onEnd: () => {
          if (level.status === "CanLoadMore") level.loadMore(PAGE);
        },
      }}
      screen={screen}
      subtitle={
        space.space.kind === "private" ? "Private. Sealed to its members’ devices." : undefined
      }
      title={name ?? ""}
    >
      {failure === null ? null : (
        <Banner action="Dismiss" failure={failure} onPress={() => setFailure(null)} />
      )}
      {loading ? <Loading /> : null}
      {empty ? (
        <Empty body="Pages you make here appear in this list." title="No pages yet" />
      ) : null}
    </Pushed>
  );
}

const top: readonly Id<"pages">[] = [];

/**
 * One level of a space's tree, a page of it at a time: the pages under `parent` (the top level
 * when null) in their order, `above` the pages over them, the topmost first, and each page's row:
 * its chevron shows the level under it, inside the row, and a long press moves, favorites or
 * trashes it. The top level is the screen's own list, which mounts the rows in view only.
 */
function useLevel(
  space: Space,
  parent: Id<"pages"> | null,
  above: readonly Id<"pages">[],
  onFailed: (failure: Failure) => void,
) {
  const wide = useWide();
  const { results, status, loadMore } = usePaginatedQuery(
    api.pages.children,
    { space: space.space._id, parent },
    { initialNumItems: PAGE },
  );
  const [open, setOpen] = useState<ReadonlySet<Id<"pages">>>(new Set());
  const fail = (error: unknown) => onFailed(failures.decode(error));
  const editor = space.member.role !== "viewer";
  const depth = above.length;
  const toggled = (page: Id<"pages">) => {
    const next = new Set(open);
    if (!next.delete(page)) next.add(page);
    setOpen(next);
  };
  const move = (page: Id<"pages">, to: Place) =>
    void client.mutation(api.pages.move, { id: page, ...to }).catch(fail);
  const actions = (page: Page, at: number) =>
    void client.query(holds, { page: page._id }).then((favorite) => menu(page, at, favorite), fail);
  const menu = (page: Page, at: number, favorite: boolean) => {
    const before = results[at - 1];
    const after = results[at + 1];
    menus.show(named(page), [
      {
        label: favorite ? "Remove from favorites" : "Add to favorites",
        glyph: favorite ? "favorited" : "favorite",
        run: () => void client.mutation(toggle, { page: page._id }),
      },
      ...(editor
        ? [
            {
              label: "New page inside",
              glyph: "new" as const,
              run: () => void createPage(space, page._id, wide).catch(fail),
            },
            ...(before === undefined
              ? []
              : [
                  {
                    label: "Move up",
                    run: () =>
                      move(page._id, place(before, results[at - 2]?._id ?? null, "before")),
                  },
                  {
                    label: "Move into the page above",
                    run: () => move(page._id, place(before, null, "inside")),
                  },
                ]),
            ...(after === undefined
              ? []
              : [{ label: "Move down", run: () => move(page._id, place(after, null, "after")) }]),
            ...(parent === null
              ? []
              : [
                  {
                    label: "Move out",
                    run: () => move(page._id, { parent: above[depth - 2] ?? null, after: parent }),
                  },
                ]),
            {
              label: "Move to trash",
              glyph: "trash" as const,
              destructive: true,
              run: () =>
                menus.confirm("Move this page to Trash?", TRASHED, "Move to Trash", () => {
                  navigator.closed(page._id);
                  client.mutation(api.pages.trash, { id: page._id }).catch(fail);
                }),
            },
          ]
        : []),
    ]);
  };
  const row = (page: Page, at: number) => (
    <>
      <Row
        depth={depth}
        emoji={page.icon}
        leading={<Disclosure onPress={() => toggled(page._id)} open={open.has(page._id)} />}
        onLongPress={() => actions(page, at)}
        onPress={() => navigator.open(space.space._id, page._id, wide)}
        title={named(page)}
      />
      {open.has(page._id) ? (
        <Level above={[...above, page._id]} onFailed={onFailed} parent={page._id} space={space} />
      ) : null}
    </>
  );
  return { results, status, loadMore, row };
}

/**
 * A level under an open page, inside its row: it ends above the page's next sibling, where no
 * scroll reaches an end, so it keeps a row to press for its next page.
 */
function Level({
  space,
  parent,
  above,
  onFailed,
}: {
  space: Space;
  parent: Id<"pages">;
  above: readonly Id<"pages">[];
  onFailed: (failure: Failure) => void;
}) {
  const { results, status, loadMore, row } = useLevel(space, parent, above, onFailed);
  const depth = above.length;
  if (status === "LoadingFirstPage") return null;
  if (results.length === 0 && status === "Exhausted")
    return <Row depth={depth} title="No pages inside" />;
  return (
    <>
      {results.map((page, at) => (
        <Fragment key={page._id}>{row(page, at)}</Fragment>
      ))}
      {status === "Exhausted" ? null : (
        <Row
          depth={depth}
          {...(status === "CanLoadMore" ? { onPress: () => loadMore(PAGE) } : {})}
          title={status === "LoadingMore" ? "Loading…" : "More pages"}
        />
      )}
    </>
  );
}

export const TRASHED =
  "It stays in Trash for 30 days with the pages inside it, until you restore it or delete it for good.";

/** A tree row's chevron: it turns open, and folds the page's subpages away. */
function Disclosure({ open, onPress }: { open: boolean; onPress: () => void }) {
  const colors = usePalette();
  return (
    <Pressable
      accessibilityLabel={open ? "Fold subpages" : "Show subpages"}
      accessibilityRole="button"
      hitSlop={12}
      onPress={onPress}
      style={[styles.disclosure, { transform: [{ rotate: open ? "90deg" : "0deg" }] }]}
    >
      <Icon color={colors.content.secondary} medium name="disclosure" size={icon.sm - 2} />
    </Pressable>
  );
}

const styles = StyleSheet.create({
  disclosure: {
    width: layout.indent,
    height: layout.indent,
    alignItems: "center",
    justifyContent: "center",
    marginRight: -spacing.xs,
  },
});
