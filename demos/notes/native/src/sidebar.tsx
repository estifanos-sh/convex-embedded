import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { pinned, toggle } from "$local/pins";
import { list as recentList } from "$local/recent";
import { usePaginatedQuery, useQuery } from "convex/react";
import { memo, useEffect, useMemo, useState, useSyncExternalStore } from "react";
import { Alert, Pressable, StyleSheet, Text, View } from "react-native";

import { account, client, menus, navigator } from "./client";
import { said } from "./failure";
import { Icon } from "./icon";
import { spoken, StatusGlyph, useStanding, type Standing } from "./pill";
import { SpaceBoundary, useSpaceName } from "./space-name";
import {
  icon,
  ios,
  layout,
  palettes,
  radius,
  space,
  touch,
  type,
  usePalette,
  useScheme,
  useWide,
  type Palette,
} from "./theme";
import { Banner, Button, Empty, IconButton, Loading, Row, Section } from "./ui";

import { Tree, type Row as TreeRow, type Space } from "../../lib/workspace";

/** Spaces, favorites and recent pages a page of the list asks for; the deployment serves 64. */
const PAGE = 32;

/** A page's name as every list shows it. */
export function named(page: { readonly title: string; readonly sealed?: unknown }): string {
  return (typeof page.sealed === "string" ? page.sealed : page.title) || "Untitled";
}

/** The person colour of a name: one of `presence`, the same for that name on every device. */
export function personOf(colors: Palette, name: string): string {
  const people = Object.values(colors.presence);
  let hash = 0;
  for (const char of name) hash = (hash * 31 + (char.codePointAt(0) ?? 0)) >>> 0;
  return people[hash % people.length] ?? colors.accent.base;
}

/** A member's initial on their person colour. */
export function Avatar({ name, size = 24 }: { name: string; size?: number }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <View
      style={[
        styles.avatar,
        {
          width: size,
          height: size,
          borderRadius: size / 2,
          backgroundColor: personOf(colors, name),
        },
      ]}
    >
      <Text style={[styles.initial, { fontSize: size * 0.46 }]}>
        {(name.trim()[0] ?? "?").toUpperCase()}
      </Text>
    </View>
  );
}

/** Opens a new page in `space` under `parent`, a private space's name sealed by the call. */
export async function createPage(
  space: Space,
  parent: Id<"pages"> | null,
  wide: boolean,
): Promise<void> {
  const id = await client.mutation(api.pages.create, {
    space: space.space._id,
    parent,
    after: null,
    title: "",
    ...(space.space.kind === "private" ? { sealed: "" } : {}),
  });
  navigator.open(space.space._id, id, wide);
}

/** Asks for a new space's name and makes it, shared or private. */
export function createSpace(): void {
  menus.show("New space", [
    { label: "Shared space", glyph: "shared", run: () => askName("shared") },
    { label: "Private space", glyph: "locked", run: () => askName("private") },
  ]);
}

function askName(kind: "shared" | "private"): void {
  menus.ask({
    title: kind === "private" ? "New private space" : "New space",
    message:
      kind === "private"
        ? "Its pages are end-to-end encrypted: only its members' devices can read them."
        : "Everyone you invite reads and edits it live.",
    placeholder: "Name",
    action: "Create",
    answer: (name) => {
      const shown = name.trim() || "Untitled space";
      void (async () => {
        const made = await client.mutation(api.spaces.create, {
          kind,
          title: kind === "private" ? "" : shown,
        });
        if (kind === "private")
          await client.mutation(api.pages.sealTitle, {
            space: made.space,
            id: made.home,
            sealed: shown,
          });
      })().catch((error: unknown) =>
        menus.confirm("Couldn’t create the space", said(error), "OK", () => undefined),
      );
    },
  });
}

/**
 * The account's menu: its name, where its writes stand in one short line, Settings and Sign out,
 * and once sync stopped, why, with its code.
 */
export function openAccount(name: string, state: Standing): void {
  const { failure } = state;
  menus.show(
    name,
    [
      ...(failure === null
        ? []
        : [
            {
              label: "Why sync stopped",
              glyph: "refused" as const,
              run: () => Alert.alert(state.label, `${failure.code}\n\n${failure.message}`),
            },
          ]),
      { label: "Settings", glyph: "settings", run: () => navigator.push({ kind: "settings" }) },
      { label: "Sign out", destructive: true, run: () => account.signOut() },
    ],
    spoken(state),
  );
}

/**
 * The workspace's index (§8.2 Sidebar): this device's favorites and recent pages, each space with
 * its page tree, then Trash and Settings. On a phone it is the stack's root under the home bar,
 * which holds the account, its standing and search; on a wide window it stands beside the page
 * and carries them itself.
 */
export function Sidebar() {
  const colors = usePalette();
  const wide = useWide();
  const beside = useSyncExternalStore(navigator.beside.subscribe, navigator.beside.get);
  const styles = sheets[useScheme()];
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: PAGE });
  return (
    <View style={styles.sidebar}>
      {wide ? <Head /> : null}
      <Favorites selected={beside?.page} />
      <Recent selected={beside?.page} />
      {spaces.status === "LoadingFirstPage" ? (
        <Loading />
      ) : spaces.results.length === 0 ? (
        <Empty
          body="A space holds pages: shared with the people you invite, or private and end-to-end encrypted."
          glyph="space"
          title="No spaces yet"
        >
          <Button glyph="new" label="New space" onPress={createSpace} />
        </Empty>
      ) : (
        spaces.results.map((space) => (
          <SpaceBoundary key={space.space._id} sealed={<SealedSpace />}>
            <SpaceSection selected={beside?.page} space={space} wide={wide} />
          </SpaceBoundary>
        ))
      )}
      <View style={styles.gap} />
      <Row glyph="new" onPress={createSpace} tint={colors.content.tertiary} title="New space" />
      <Row glyph="trash" onPress={() => navigator.push({ kind: "trash" })} title="Trash" />
      <Row glyph="settings" onPress={() => navigator.push({ kind: "settings" })} title="Settings" />
    </View>
  );
}

/** A wide sidebar's head: the account with its standing's glyph, then search. */
function Head() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const name = useSyncExternalStore(account.state.subscribe, account.state.get).name ?? "";
  const state = useStanding();
  return (
    <>
      <Pressable
        accessibilityHint="Opens your account's menu"
        accessibilityLabel={`${name}, ${spoken(state)}`}
        accessibilityRole="button"
        android_ripple={{ color: colors.background.hover }}
        onPress={() => openAccount(name, state)}
        style={({ pressed }) => [styles.account, ios && pressed && styles.pressed]}
      >
        <Avatar name={name} />
        <Text numberOfLines={1} style={styles.accountName}>
          {name}
        </Text>
        <StatusGlyph />
      </Pressable>
      <Pressable
        accessibilityRole="search"
        android_ripple={{ color: colors.background.hover }}
        onPress={() => navigator.push({ kind: "search", query: "" })}
        style={styles.search}
      >
        <Icon color={colors.content.tertiary} name="search" size={icon.md} />
        <Text style={styles.searchHint}>Search</Text>
      </Pressable>
    </>
  );
}

/** A private space this device cannot open yet: its name and pages are sealed. */
function SealedSpace() {
  const colors = usePalette();
  return (
    <>
      <Section
        leading={<Icon color={colors.status.sealed} name="locked" size={icon.sm - 2} />}
        title="Private space"
      />
      <Row
        glyph="sealed"
        tint={colors.content.tertiary}
        title="Encrypted. Unlock this device to read it."
      />
    </>
  );
}

function Favorites({ selected }: { selected: Id<"pages"> | undefined }) {
  const wide = useWide();
  const pins = useQuery(pinned, { paginationOpts: { numItems: PAGE, cursor: null } });
  if (pins === undefined || pins.page.length === 0) return null;
  return (
    <>
      <Section title="Favorites" />
      {pins.page.map((page) => (
        <Row
          emoji={page.icon}
          glyph="page"
          key={page._id}
          onPress={() => navigator.open(page.space, page._id, wide)}
          selected={selected === page._id}
          title={named(page)}
        />
      ))}
    </>
  );
}

function Recent({ selected }: { selected: Id<"pages"> | undefined }) {
  const wide = useWide();
  const visits = useQuery(recentList, { paginationOpts: { numItems: 5, cursor: null } });
  if (visits === undefined || visits.page.length === 0) return null;
  return (
    <>
      <Section title="Recent" />
      {visits.page.map(({ page }) => (
        <Row
          emoji={page.icon}
          glyph="page"
          key={page._id}
          onPress={() => navigator.open(page.space, page._id, wide)}
          selected={selected === page._id}
          title={named(page)}
        />
      ))}
    </>
  );
}

/**
 * One space and its page tree: the tree is the space row's, joined to its pages as they load, a
 * page's subpages shown until its chevron folds them.
 */
const SpaceSection = memo(function SpaceSection({
  space,
  selected,
  wide,
}: {
  space: Space;
  selected: Id<"pages"> | undefined;
  wide: boolean;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const pages = usePaginatedQuery(
    api.pages.list,
    { space: space.space._id },
    { initialNumItems: 64 },
  );
  const { status, loadMore } = pages;
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(64);
  }, [status, loadMore]);
  const [folded, setFolded] = useState<ReadonlySet<Id<"pages">>>(new Set());
  const tree = useMemo(
    () =>
      new Tree(space.space.pages, new Map(pages.results.map((page) => [page._id, page])), folded),
    [folded, pages.results, space.space.pages],
  );
  const [failure, setFailure] = useState<string | null>(null);
  const fail = (error: unknown) => setFailure(said(error));
  const editor = space.member.role !== "viewer";
  const name = useSpaceName(space);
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
    menus.show(page === undefined ? undefined : named(page), [
      {
        label: "Add to favorites",
        glyph: "favorite",
        run: () => void client.mutation(toggle, { page: row.page }),
      },
      ...(editor
        ? [
            {
              label: "New subpage",
              glyph: "new" as const,
              run: () => void createPage(space, row.page, wide).catch(fail),
            },
            ...(before === undefined
              ? []
              : [
                  { label: "Move up", run: () => move(row, before.page, "before") },
                  { label: "Move into page above", run: () => move(row, before.page, "inside") },
                ]),
            ...(after === undefined
              ? []
              : [{ label: "Move down", run: () => move(row, after.page, "after") }]),
            ...(row.parent === null
              ? []
              : [{ label: "Move out", run: () => move(row, row.parent ?? row.page, "after") }]),
            ...(row.page === space.space.home
              ? []
              : [
                  {
                    label: "Move to trash",
                    glyph: "trash" as const,
                    destructive: true,
                    run: () => {
                      navigator.closed(row.page);
                      client.mutation(api.pages.trash, { id: row.page }).catch(fail);
                    },
                  },
                ]),
          ]
        : []),
    ]);
  };
  return (
    <>
      <Section
        leading={
          space.space.kind === "private" ? (
            <Icon color={colors.status.sealed} name="locked" size={icon.sm - 2} />
          ) : (
            <Icon color={colors.content.tertiary} name="space" size={icon.sm - 2} />
          )
        }
        title={name ?? ""}
      >
        {editor ? (
          <IconButton
            glyph="new"
            label={`New page in ${name ?? "this space"}`}
            onPress={() => void createPage(space, null, wide).catch(fail)}
            size={icon.md}
          />
        ) : null}
        <IconButton
          glyph="invite"
          label="Share"
          onPress={() => navigator.push({ kind: "share", space: space.space._id })}
          size={icon.md}
        />
      </Section>
      {failure === null ? null : (
        <View style={styles.banner}>
          <Banner action="Dismiss" message={failure} onPress={() => setFailure(null)} />
        </View>
      )}
      {pages.status === "LoadingFirstPage" ? (
        <Loading />
      ) : (
        tree.rows.map((row) =>
          row.row === undefined ? null : (
            <Row
              depth={row.depth}
              emoji={row.row.icon}
              glyph="page"
              key={row.page}
              leading={
                <Disclosure
                  open={!folded.has(row.page)}
                  shown={row.children}
                  onPress={() => fold(row.page)}
                />
              }
              onLongPress={() => actions(row)}
              onPress={() => navigator.open(space.space._id, row.page, wide)}
              selected={selected === row.page}
              title={named(row.row)}
            />
          ),
        )
      )}
    </>
  );
});

/** A tree row's chevron: it rotates open, and leaves its width when the page has no subpages. */
function Disclosure({
  shown,
  open,
  onPress,
}: {
  shown: boolean;
  open: boolean;
  onPress: () => void;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  if (!shown) return <View style={styles.disclosure} />;
  return (
    <Pressable
      accessibilityLabel={open ? "Collapse" : "Expand"}
      accessibilityRole="button"
      hitSlop={10}
      onPress={onPress}
      style={[styles.disclosure, { transform: [{ rotate: open ? "90deg" : "0deg" }] }]}
    >
      <Icon color={colors.content.tertiary} name="disclosure" size={icon.sm} />
    </Pressable>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    sidebar: { paddingBottom: space.xxl },
    account: {
      minHeight: touch,
      paddingHorizontal: space.lg,
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
    },
    pressed: { opacity: 0.6 },
    avatar: { alignItems: "center", justifyContent: "center" },
    initial: { fontFamily: type.family, fontWeight: "600", color: "#ffffff" },
    accountName: {
      flexShrink: 1,
      fontFamily: type.family,
      fontSize: type.size.label,
      fontWeight: "500",
      color: colors.content.primary,
    },
    search: {
      minHeight: 36,
      marginHorizontal: space.lg,
      marginVertical: space.sm,
      paddingHorizontal: space.md,
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
      overflow: "hidden",
      backgroundColor: colors.background.inset,
      borderRadius: ios ? radius.small : radius.pill,
      borderCurve: "continuous",
    },
    searchHint: {
      fontFamily: type.family,
      fontSize: type.size.body,
      color: colors.content.tertiary,
    },
    gap: { height: space.lg },
    banner: { paddingHorizontal: space.lg },
    disclosure: {
      width: layout.indent,
      height: layout.indent,
      marginLeft: -space.xs,
      alignItems: "center",
      justifyContent: "center",
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
