import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { pinned } from "$local/pins";
import { list as recentList } from "$local/recent";
import { usePaginatedQuery, useQuery } from "convex/react";
import { useState, useSyncExternalStore } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { account, menus, navigator } from "./client";
import { Icon } from "./icon";
import { why } from "./refusal";
import { createPage, createSpace, named, openMenu } from "./commands";
import { SpaceBoundary, useSpaceName } from "./space-name";
import { sentence, spoken, useStanding, explain } from "./stance";
import {
  corner,
  icon,
  ios,
  palettes,
  space,
  text,
  usePalette,
  useScheme,
  useWide,
  type Palette,
} from "./theme";
import { Button, Empty, Group, IconButton, Loading, Row, Section } from "./ui";
import { ago } from "./when";

import { spaceName, type Space } from "../../lib/workspace";

/** Spaces a page of the list asks for; the deployment serves 64. */
const PAGE = 32;

/** The pages of Recent, and so the pages whose last write Home checks for a refusal. */
const RECENT = 5;

function useName(): string {
  return useSyncExternalStore(account.state.subscribe, account.state.get).name ?? "";
}

/**
 * Home: what needs you first, in plain words (a write the deployment refused), then the spaces
 * and the pages opened last. Everything else is quiet: the standing speaks only when it has
 * something to say.
 */
export function HomeList() {
  const styles = sheets[useScheme()];
  const state = useStanding();
  const line = sentence(state);
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: PAGE });
  const visits = useQuery(recentList, { paginationOpts: { numItems: RECENT, cursor: null } });
  return (
    <View style={styles.list}>
      {line === null ? null : (
        <Pressable
          accessibilityLiveRegion="polite"
          disabled={state.failure === null}
          onPress={() => explain(state)}
        >
          <Text style={[text.subhead, styles.standing]}>{line}</Text>
        </Pressable>
      )}
      {(visits?.page ?? []).map(({ page }) => (
        <Refused key={page._id} page={page._id} space={page.space} title={named(page)} />
      ))}
      <Section title="Spaces" />
      {spaces.status === "LoadingFirstPage" ? (
        <Loading />
      ) : spaces.results.length === 0 ? (
        <Empty
          body="A space holds pages: shared with the people you invite, or private and sealed to your devices."
          title="No spaces yet"
        >
          <Button label="New space" onPress={createSpace} />
          <Button
            kind="plain"
            label="Scan to join"
            onPress={() => navigator.push({ kind: "scan" })}
          />
        </Empty>
      ) : (
        <Group>
          {spaces.results.map((each) => (
            <SpaceBoundary key={each.space._id} sealed={<SealedSpace />}>
              <SpaceRow space={each} />
            </SpaceBoundary>
          ))}
        </Group>
      )}
      <Favorites />
      {visits === undefined || visits.page.length === 0 ? null : (
        <>
          <Section title="Recent" />
          <Group>
            {visits.page.map(({ page }) => (
              <PageRow key={page._id} page={page} />
            ))}
          </Group>
        </>
      )}
    </View>
  );
}

/** A page as Home lists it: its name, and when it was last written. */
function PageRow({
  page,
}: {
  page: {
    readonly _id: Id<"pages">;
    readonly space: Id<"spaces">;
    readonly title: string;
    readonly sealed?: unknown;
    readonly icon?: string;
    readonly updatedAt: number;
  };
}) {
  const wide = useWide();
  return (
    <Row
      detail={`Edited ${ago(page.updatedAt, Date.now())}`}
      emoji={page.icon}
      onPress={() => navigator.open(page.space, page._id, wide)}
      title={named(page)}
    />
  );
}

function SpaceRow({ space }: { space: Space }) {
  const name = useSpaceName(space);
  return (
    <Row
      chevron
      detail={ios ? undefined : space.space.kind === "private" ? "Private" : undefined}
      onPress={() => navigator.push({ kind: "space", space: space.space._id })}
      title={name ?? ""}
      value={ios && space.space.kind === "private" ? "Private" : undefined}
    />
  );
}

/** A private space this device cannot open yet: its name is sealed with its pages. */
function SealedSpace() {
  return <Row detail="It opens once one of your devices adds this one." title="Private space" />;
}

function Favorites() {
  const wide = useWide();
  const pins = useQuery(pinned, { paginationOpts: { numItems: PAGE, cursor: null } });
  if (pins === undefined || pins.page.length === 0) return null;
  return (
    <>
      <Section title="Favorites" />
      <Group>
        {pins.page.map((page) => (
          <Row
            emoji={page.icon}
            key={page._id}
            onPress={() => navigator.open(page.space, page._id, wide)}
            title={named(page)}
          />
        ))}
      </Group>
    </>
  );
}

/**
 * A recent page whose newest revision is a write the deployment refused: it needs you. It says
 * what happened and opens the page's history, where the edit is kept (Principle 5). Android's card
 * carries Review and Later; Later puts it away until the app opens again.
 */
function Refused({
  page,
  space,
  title,
}: {
  page: Id<"pages">;
  space: Id<"spaces">;
  title: string;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const revisions = usePaginatedQuery(api.rev.list, { id: page }, { initialNumItems: 1 });
  const [later, setLater] = useState(false);
  const newest = revisions.results[0];
  if (later || newest === undefined || newest.origin !== "rejected") return null;
  const review = () => navigator.push({ kind: "history", space, page });
  const said = `${why(newest)} It’s kept in the page’s history.`;
  if (!ios)
    return (
      <View style={styles.card}>
        <Text style={[text.body, styles.cardTitle]}>Your edit to {title} wasn’t saved</Text>
        <Text style={[text.subhead, styles.muted]}>{said}</Text>
        <View style={styles.cardActions}>
          <Pressable
            accessibilityRole="button"
            android_ripple={{ color: colors.background.hover }}
            onPress={review}
            style={styles.review}
          >
            <Text style={[text.button, { color: colors.content.onAccent }]}>Review</Text>
          </Pressable>
          <Pressable accessibilityRole="button" onPress={() => setLater(true)} style={styles.later}>
            <Text style={[text.button, styles.ink]}>Later</Text>
          </Pressable>
        </View>
      </View>
    );
  return (
    <View style={styles.needs}>
      <Group>
        <Row
          chevron
          detail={said}
          leading={<View style={styles.dot} />}
          onPress={review}
          strong
          title={`Your edit to ${title} wasn’t saved`}
        />
      </Group>
    </View>
  );
}

/** A new page in one of the spaces this account edits, or a new space. */
export function useCompose(wide: boolean): () => void {
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: PAGE });
  const editable = spaces.results.filter((each) => each.member.role !== "viewer");
  return () =>
    menus.show("New page in", [
      ...editable.map((each) => ({
        label: spaceName(each) ?? "Your private space",
        run: () => void createPage(each, null, wide),
      })),
      { label: "A new space", run: createSpace },
      { label: "Scan to join", run: () => navigator.push({ kind: "scan" }) },
    ]);
}

/**
 * iOS's bottom controls, floating over the list on glass: Search, which opens the search screen,
 * and compose.
 */
export function GlassBar() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const compose = useCompose(false);
  return (
    <View pointerEvents="box-none" style={[styles.glassBar, { bottom: insets.bottom + 4 }]}>
      <Pressable
        accessibilityRole="search"
        onPress={() => navigator.push({ kind: "search", query: "" })}
        style={[styles.glass, styles.pill]}
      >
        <Icon color={colors.content.secondary} name="search" size={icon.md} />
        <Text style={[text.body, styles.muted]}>Search</Text>
      </Pressable>
      <Pressable
        accessibilityLabel="New page"
        accessibilityRole="button"
        onPress={compose}
        style={[styles.glass, styles.round]}
      >
        <Icon color={colors.content.primary} name="compose" size={icon.lg} />
      </Pressable>
    </View>
  );
}

/** Room under the list for the floating controls. */
export const barRoom = 48 + 2 * space.lg;

/** Android's home head: the menu and search in the top app bar, then the headline. */
export function HomeHead() {
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const name = useName();
  const state = useStanding();
  return (
    <View style={[styles.head, { paddingTop: insets.top }]}>
      <View style={styles.headBar}>
        <IconButton
          glyph="menu"
          label={`${name}, ${spoken(state)}`}
          onPress={() => openMenu(name, state)}
          size={24}
        />
        <IconButton
          glyph="search"
          label="Search"
          onPress={() => navigator.push({ kind: "search", query: "" })}
          size={24}
        />
      </View>
      <Text accessibilityRole="header" style={[text.large, styles.headline]}>
        Notes
      </Text>
    </View>
  );
}

/** iOS's trailing bar item: the account's menu. */
export function MoreButton() {
  const name = useName();
  const state = useStanding();
  return (
    <IconButton
      glyph="more"
      label={`${name}, ${spoken(state)}`}
      onPress={() => openMenu(name, state)}
    />
  );
}

/** Android's floating action button: a new page, above the navigation bar. */
export function ComposeFab() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const compose = useCompose(false);
  return (
    <View style={[styles.fab, { bottom: insets.bottom + space.lg }]}>
      <Pressable
        accessibilityLabel="New page"
        accessibilityRole="button"
        android_ripple={{ color: colors.background.hover }}
        onPress={compose}
        style={styles.fabButton}
      >
        <Icon color={colors.content.onAccent} name="compose" size={icon.xl} />
      </Pressable>
    </View>
  );
}

/** Room under the list for the floating action button. */
export const fabRoom = 56 + 2 * space.lg;

function sheet(colors: Palette) {
  return StyleSheet.create({
    list: { paddingBottom: space.xxl },
    ink: { color: colors.content.primary },
    muted: { color: colors.content.secondary },
    standing: {
      paddingHorizontal: space.xl,
      paddingBottom: space.sm,
      color: colors.content.secondary,
    },
    needs: { paddingTop: space.sm },
    dot: {
      width: 8,
      height: 8,
      borderRadius: 4,
      backgroundColor: colors.content.primary,
    },
    card: {
      marginHorizontal: space.lg,
      marginTop: space.sm,
      padding: space.lg,
      gap: space.xs,
      backgroundColor: colors.background.primary,
      borderRadius: corner.card,
    },
    cardTitle: { color: colors.content.primary, fontWeight: "500" },
    cardActions: { flexDirection: "row", gap: space.sm, marginTop: space.md },
    review: {
      height: 40,
      paddingHorizontal: space.xl,
      justifyContent: "center",
      overflow: "hidden",
      borderRadius: 20,
      backgroundColor: colors.accent.base,
    },
    later: { height: 40, paddingHorizontal: space.md, justifyContent: "center" },
    glassBar: {
      position: "absolute",
      left: space.lg,
      right: space.lg,
      flexDirection: "row",
      gap: 10,
    },
    glass: {
      height: 48,
      alignItems: "center",
      borderRadius: 24,
      borderCurve: "continuous",
      backgroundColor: `${colors.background.secondary}e0`,
      borderWidth: StyleSheet.hairlineWidth,
      borderColor: colors.line.standard,
      shadowColor: colors.shadow.e2,
      shadowOpacity: 1,
      shadowRadius: 20,
      shadowOffset: { width: 0, height: 6 },
    },
    pill: { flex: 1, flexDirection: "row", gap: space.sm, paddingHorizontal: space.lg },
    round: { width: 48, justifyContent: "center" },
    head: { backgroundColor: colors.background.secondary },
    headBar: {
      height: 64,
      paddingHorizontal: space.xs,
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "space-between",
    },
    headline: {
      paddingHorizontal: space.xl,
      paddingTop: space.sm,
      paddingBottom: space.md,
      color: colors.content.primary,
    },
    fab: {
      position: "absolute",
      right: space.lg,
      borderRadius: 16,
      backgroundColor: colors.accent.base,
      elevation: 3,
      shadowColor: colors.shadow.e2,
      shadowOpacity: 1,
      shadowRadius: 6,
      shadowOffset: { width: 0, height: 3 },
    },
    fabButton: {
      width: 56,
      height: 56,
      alignItems: "center",
      justifyContent: "center",
      overflow: "hidden",
      borderRadius: 16,
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };

/**
 * A wide window's sidebar (§8.2 Sidebar): Home's list in a column beside the page, under its own
 * head (the title, the account's menu and search), since no navigation bar stands over it.
 */
export function Sidebar() {
  const colors = usePalette();
  const styles = sidebarSheets[useScheme()];
  return (
    <View>
      <View style={styles.head}>
        <Text accessibilityRole="header" style={[text.large, styles.title]}>
          Notes
        </Text>
        <MoreButton />
      </View>
      <Pressable
        accessibilityRole="search"
        android_ripple={{ color: colors.background.hover }}
        onPress={() => navigator.push({ kind: "search", query: "" })}
        style={styles.search}
      >
        <Icon color={colors.content.secondary} name="search" size={icon.md} />
        <Text style={[text.body, styles.hint]}>Search</Text>
      </Pressable>
      <HomeList />
    </View>
  );
}

function sidebarSheet(colors: Palette) {
  return StyleSheet.create({
    head: {
      paddingHorizontal: space.xl,
      paddingTop: space.sm,
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "space-between",
    },
    title: { color: colors.content.primary },
    search: {
      minHeight: 40,
      marginHorizontal: space.lg,
      marginVertical: space.sm,
      paddingHorizontal: space.md,
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
      overflow: "hidden",
      backgroundColor: colors.background.secondary,
      borderRadius: ios ? corner.field : 28,
      borderCurve: "continuous",
    },
    hint: { color: colors.content.secondary },
  });
}

const sidebarSheets = { light: sidebarSheet(palettes.light), dark: sidebarSheet(palettes.dark) };
