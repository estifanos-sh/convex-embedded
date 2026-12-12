import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { pinned, toggle } from "$local/pins";
import { usePaginatedQuery, useQuery } from "convex/react";
import { useEffect, useMemo, useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";

import { client, menus, navigator } from "./client";
import { createPage, named } from "./commands";
import { decodeFailure, type Failure } from "./failure";
import { Icon } from "./icon";
import { Pushed } from "./screens";
import { SpaceBoundary, useSpaceName } from "./space-name";
import { icon, layout, space as spacing, usePalette, useWide } from "./theme";
import { Banner, Empty, Footnote, Group, IconButton, Loading, Row } from "./ui";

import { Tree, type Row as TreeRow, type Space } from "../../lib/workspace";

/**
 * One space (§8.2 Sidebar, a space's tree): its pages as a tree, a page's subpages shown until its
 * chevron folds them, Share and a new page in the bar. A long press moves, favorites or trashes.
 */
export function SpaceScreen({ screen, space }: { screen: string; space: Id<"spaces"> }) {
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 32 });
  const held = spaces.results.find((each) => each.space._id === space);
  return (
    <SpaceBoundary
      sealed={
        <Pushed screen={screen} title="Sealed space">
          <Footnote>This space opens once one of your devices adds this one.</Footnote>
        </Pushed>
      }
    >
      {held === undefined ? (
        <Pushed screen={screen} title="">
          <Loading />
        </Pushed>
      ) : (
        <Opened screen={screen} space={held} />
      )}
    </SpaceBoundary>
  );
}

function Opened({ screen, space }: { screen: string; space: Space }) {
  const wide = useWide();
  const name = useSpaceName(space);
  const editor = space.member.role !== "viewer";
  const [failure, setFailure] = useState<Failure | null>(null);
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
                  setFailure(decodeFailure(error)),
                )
              }
            />
          ) : null}
        </>
      }
      screen={screen}
      subtitle={
        space.space.kind === "private" ? "Private. Sealed to its members’ devices." : undefined
      }
      title={name ?? ""}
    >
      {failure === null ? null : (
        <Banner action="Dismiss" failure={failure} onPress={() => setFailure(null)} />
      )}
      <Pages onFailed={setFailure} space={space} />
    </Pushed>
  );
}

function Pages({ space, onFailed }: { space: Space; onFailed: (failure: Failure) => void }) {
  const wide = useWide();
  const pages = usePaginatedQuery(
    api.pages.list,
    { space: space.space._id },
    { initialNumItems: 64 },
  );
  const { status, loadMore } = pages;
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(64);
  }, [status, loadMore]);
  const pins = useQuery(pinned, { paginationOpts: { numItems: 64, cursor: null } });
  const [folded, setFolded] = useState<ReadonlySet<Id<"pages">>>(new Set());
  const tree = useMemo(
    () =>
      new Tree(space.space.pages, new Map(pages.results.map((page) => [page._id, page])), folded),
    [folded, pages.results, space.space.pages],
  );
  const fail = (error: unknown) => onFailed(decodeFailure(error));
  const editor = space.member.role !== "viewer";
  const fold = (page: Id<"pages">) => {
    const next = new Set(folded);
    if (!next.delete(page)) next.add(page);
    setFolded(next);
  };
  const move = (row: TreeRow, target: Id<"pages">, where: "before" | "after" | "inside") => {
    const to = tree.moved(row.page, target, where);
    if (to === undefined) return;
    client.mutation(api.pages.move, { id: row.page, ...to }).catch(fail);
  };
  const actions = (row: TreeRow) => {
    const siblings = tree.rows.filter((other) => other.parent === row.parent);
    const index = siblings.findIndex((other) => other.page === row.page);
    const before = siblings[index - 1];
    const after = siblings[index + 1];
    const page = row.row;
    const favorite = pins?.page.some((each) => each._id === row.page) === true;
    menus.show(page === undefined ? undefined : named(page), [
      {
        label: favorite ? "Remove from favorites" : "Add to favorites",
        glyph: favorite ? "favorited" : "favorite",
        run: () => void client.mutation(toggle, { page: row.page }),
      },
      ...(editor
        ? [
            {
              label: "New page inside",
              glyph: "new" as const,
              run: () => void createPage(space, row.page, wide).catch(fail),
            },
            ...(before === undefined
              ? []
              : [
                  { label: "Move up", run: () => move(row, before.page, "before") },
                  {
                    label: "Move into the page above",
                    run: () => move(row, before.page, "inside"),
                  },
                ]),
            ...(after === undefined
              ? []
              : [{ label: "Move down", run: () => move(row, after.page, "after") }]),
            ...(row.parent === null
              ? []
              : [{ label: "Move out", run: () => move(row, row.parent ?? row.page, "after") }]),
            {
              label: "Move to trash",
              glyph: "trash" as const,
              destructive: true,
              run: () =>
                menus.confirm("Move this page to Trash?", TRASHED, "Move to Trash", () => {
                  navigator.closed(row.page);
                  client.mutation(api.pages.trash, { id: row.page }).catch(fail);
                }),
            },
          ]
        : []),
    ]);
  };
  if (pages.status === "LoadingFirstPage") return <Loading />;
  const rows = tree.rows.filter((row) => row.row !== undefined);
  const parents = rows.some((row) => row.children);
  if (rows.length === 0)
    return <Empty body="Pages you make here appear in this list." title="No pages yet" />;
  return (
    <Group>
      {rows.map((row) =>
        row.row === undefined ? null : (
          <Row
            depth={row.depth}
            emoji={row.row.icon}
            key={row.page}
            leading={
              row.children ? (
                <Disclosure onPress={() => fold(row.page)} open={!folded.has(row.page)} />
              ) : parents ? (
                <View style={styles.disclosure} />
              ) : undefined
            }
            onLongPress={() => actions(row)}
            onPress={() => navigator.open(space.space._id, row.page, wide)}
            title={named(row.row)}
          />
        ),
      )}
    </Group>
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
