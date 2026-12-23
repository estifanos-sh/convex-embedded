import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { pinned } from "$local/pins";
import { list as recentList } from "$local/recent";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import { useState, useSyncExternalStore } from "react";
import { Pressable, StyleSheet, Text, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { account, failures, menus, navigator } from "./client";
import { Icon } from "./icon";
import { state as keysState } from "./keys";
import { Person } from "./mark";
import { detail } from "../../lib/failure";
import {
  RECENT,
  called,
  refusal,
  refusedLine,
  refusedTitle,
  unexplained,
  unsavedTitle,
  why,
} from "../../lib/refused";
import { createSpace, named, openMenu, spaceLabel } from "./commands";
import { PAGE, spaceTitle } from "../../lib/workspace";
import { badge, sentence, spoken, useStanding, explain, type Stance } from "./stance";
import {
  corner,
  ground,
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
import { Button, Details, Empty, Group, IconButton, Loading, Row, Section } from "./ui";
import { useNow } from "./when";
import { ago } from "../../lib/when";

import { spaceDetail, spaceLocked, type Page, type Space } from "../../lib/workspace";
import { useLock } from "../../lib/hooks";

/** Spaces a page of the list asks for; the deployment serves 64. */

/** The signed-in account's name, rendering again when it changes. */
export function useName(): string {
  return useSyncExternalStore(account.state.subscribe, () => account.name);
}

/**
 * Home: what needs you first, in plain words (a write the deployment refused), then the spaces
 * and the pages opened last. On iOS the badge over the list says how sync stands; Android's
 * standing speaks only when it has something to say.
 */
export function HomeList() {
  const styles = sheets[useScheme()];
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: PAGE });
  const visits = useQuery(recentList, { paginationOpts: { numItems: RECENT, cursor: null } });
  const lock = useLock();
  return (
    <View style={styles.list}>
      {ios ? null : <StandingLine />}
      <NotSaved />
      {(visits?.page ?? []).map(({ page }) => (
        <Refused key={page._id} page={page._id} space={page.space} />
      ))}
      {spaces.status === "LoadingFirstPage" ? (
        <Loading />
      ) : spaces.results.length === 0 && spaces.status === "Exhausted" ? (
        <Empty
          body="A space holds your pages. Seal it to your own devices, or share it with people you invite."
          title="Make your first space"
        >
          <Button
            disabled={lock.kind === "unloaded"}
            label={spaceLabel(lock)}
            onPress={() => createSpace(lock)}
          />
          <Button
            kind="plain"
            label="Scan to join"
            onPress={() => navigator.push({ kind: "scan" })}
          />
        </Empty>
      ) : (
        <Group>
          {spaces.results.map((each) => (
            <SpaceRow key={each.space._id} space={each} />
          ))}
          {spaces.status === "Exhausted" ? null : (
            <Row
              {...(spaces.status === "CanLoadMore" ? { onPress: () => spaces.loadMore(PAGE) } : {})}
              title={spaces.status === "CanLoadMore" ? "More spaces" : "Loading…"}
            />
          )}
        </Group>
      )}
      <Favorites />
      <Recent />
    </View>
  );
}

/**
 * Android's line under the head on how sync stands, when there is something to say. Its own
 * component, so a write's count changing each keystroke renders this line alone, never the list.
 */
function StandingLine() {
  const styles = sheets[useScheme()];
  const state = useStanding();
  const line = sentence(state);
  if (line === null) return null;
  return (
    <Pressable
      accessibilityLiveRegion="polite"
      disabled={state.kind !== "stopped"}
      onPress={() => explain(state)}
    >
      <Text style={[text.subhead, styles.standing]}>{line}</Text>
    </Pressable>
  );
}

/** A page as Home lists it: its name, and when it was last written. */
function PageRow({ page }: { page: Pick<Page, "_id" | "space" | "title" | "icon" | "updatedAt"> }) {
  const wide = useWide();
  const now = useNow();
  return (
    <Row
      detail={`Edited ${ago(page.updatedAt, now)}`}
      emoji={page.icon}
      onPress={() => navigator.open(page.space, page._id, wide)}
      title={named(page)}
    />
  );
}

/** The pages this device opened last. */
function Recent() {
  const visits = useQuery(recentList, { paginationOpts: { numItems: RECENT, cursor: null } });
  const shown = visits?.page ?? [];
  if (shown.length === 0) return null;
  return (
    <>
      <Section title="Recent" />
      <Group>
        {shown.map(({ page }) => (
          <PageRow key={page._id} page={page} />
        ))}
      </Group>
    </>
  );
}

/** A space in Home's list: sealed or shared at a glance, its name, and whether you only read it. */
function SpaceRow({ space }: { space: Space }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const name = spaceTitle(space);
  const sealed = space.space.kind === "private";
  const keys = useQuery(keysState, {});
  const locked = spaceLocked(space);
  const detail = spaceDetail(space);
  return (
    <Row
      chevron
      detail={detail}
      leading={
        <View style={styles.tile}>
          <Icon
            color={colors.content.primary}
            medium
            name={sealed ? "sealed" : "shared"}
            size={icon.md}
          />
        </View>
      }
      onPress={() =>
        navigator.push(
          locked && keys?.kind === "locked"
            ? { kind: "unlock" }
            : { kind: "space", space: space.space._id },
        )
      }
      title={name ?? ""}
    />
  );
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
function Refused({ page, space }: { page: Id<"pages">; space: Id<"spaces"> }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const newest = refusal(useQuery(api.rev.newest, { id: page }));
  const answer = useQuery(api.pages.get, { id: page });
  const [later, setLater] = useState(false);
  if (later || newest === undefined || answer === undefined || answer === null) return null;
  const title = named(answer.page);
  const review = () => navigator.push({ kind: "history", space, page });
  const said = refusedLine(newest);
  const code = unexplained(newest);
  if (!ios)
    return (
      <View style={styles.card}>
        <Text style={[text.body, styles.cardTitle]}>{refusedTitle(title)}</Text>
        <Text style={[text.subhead, styles.muted]}>{said}</Text>
        {code === undefined ? null : <Details code={code} />}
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
          title={refusedTitle(title)}
        />
      </Group>
      {code === undefined ? null : <Details code={code} />}
    </View>
  );
}

/**
 * The calls the deployment refused once no caller was left to hear them (`rev:unsaved`): first on
 * Home, each saying what it was and why, until Dismiss removes it. Nothing shows until the list's
 * first page lands, and it grows a page at a time.
 */
function NotSaved() {
  const styles = sheets[useScheme()];
  const dismiss = useMutation(api.rev.dismiss);
  const unsaved = usePaginatedQuery(api.rev.unsaved, {}, { initialNumItems: PAGE });
  if (unsaved.results.length === 0) return null;
  return (
    <View style={styles.needs}>
      <Section title="Not saved" />
      <Group>
        {unsaved.results.map((call) => {
          const refused = called(call);
          const code = unexplained(refused);
          return (
            <View key={call.revId}>
              <Row
                detail={why(refused)}
                leading={<View style={styles.dot} />}
                strong
                title={unsavedTitle(call)}
                trailing={
                  <Button
                    kind="plain"
                    label="Dismiss"
                    onPress={() =>
                      void dismiss({ revId: call.revId }).catch((error: unknown) =>
                        menus.confirm(
                          "That didn’t go through",
                          detail(failures.decode(error)),
                          "OK",
                          () => undefined,
                        ),
                      )
                    }
                  />
                }
              />
              {code === undefined ? null : <Details code={code} />}
            </View>
          );
        })}
        {unsaved.status === "Exhausted" ? null : (
          <Row
            {...(unsaved.status === "CanLoadMore" ? { onPress: () => unsaved.loadMore(PAGE) } : {})}
            title={unsaved.status === "CanLoadMore" ? "More" : "Loading…"}
          />
        )}
      </Group>
    </View>
  );
}

/**
 * iOS's bottom toolbar: one search field, as UIKit draws a bottom search bar, on the bar's own
 * paper under a hairline. A new page is made inside its space; a new space from the account's menu.
 */
export function Toolbar() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  return (
    <View style={[styles.toolbar, { paddingBottom: insets.bottom }]}>
      <Pressable
        accessibilityLabel="Search"
        accessibilityRole="search"
        onPress={() => navigator.push({ kind: "search", query: "" })}
        style={({ pressed }) => [styles.search, pressed && styles.pressed]}
      >
        <Icon color={colors.content.secondary} name="search" size={icon.md} />
        <Text style={[text.body, styles.hint]}>Search</Text>
      </Pressable>
    </View>
  );
}

/** Android's home head: the menu and search in the top app bar. */
export function HomeHead() {
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const name = useName();
  const state = useStanding();
  const lock = useLock();
  return (
    <View style={[styles.head, { paddingTop: insets.top }]}>
      <View style={styles.headBar}>
        <IconButton
          glyph="menu"
          label={`${name}, ${spoken(state)}`}
          onPress={() => openMenu(name, state, lock)}
          size={24}
        />
        <IconButton
          glyph="search"
          label="Search"
          onPress={() => navigator.push({ kind: "search", query: "" })}
          size={24}
        />
      </View>
    </View>
  );
}

/**
 * iOS's leading bar item: how sync stands in a few words, always shown (Up to date, Offline,
 * Linked to 1 device). It opens Settings, which says it whole, or why sync stopped.
 */
export function SyncBadge() {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const state = useStanding();
  const quiet = state.kind === "synced" && state.links === 0;
  const color = quiet ? colors.content.secondary : colors.content.primary;
  return (
    <Pressable
      accessibilityHint={sentence(state) ?? undefined}
      accessibilityLabel={badge(state)}
      accessibilityRole="button"
      hitSlop={8}
      onPress={() =>
        state.kind === "stopped" ? explain(state) : navigator.push({ kind: "settings" })
      }
      style={styles.badge}
    >
      <Icon color={color} medium name={glyph(state)} size={icon.sm} />
      <Text numberOfLines={1} style={[text.subhead, styles.badgeText, { color }]}>
        {badge(state)}
      </Text>
    </Pressable>
  );
}

function glyph(state: Stance): "nearby" | "synced" | "unsettled" | "offline" | "refused" {
  if (state.links > 0) return "nearby";
  switch (state.kind) {
    case "synced":
      return "synced";
    case "unsettled":
    case "unsigned":
    case "elsewhere":
    case "dialed":
      return "unsettled";
    case "stopped":
      return "refused";
    default:
      return "offline";
  }
}

/** iOS's trailing bar item: the account's mark, which opens its menu. */
export function AccountButton() {
  const name = useName();
  const state = useStanding();
  const lock = useLock();
  return (
    <Pressable
      accessibilityLabel={`${name}, ${spoken(state)}`}
      accessibilityRole="button"
      hitSlop={8}
      onPress={() => openMenu(name, state, lock)}
    >
      <Person name={name} size={32} />
    </Pressable>
  );
}

/** A wide window's sidebar head: the account's menu. */
function MoreButton() {
  const name = useName();
  const state = useStanding();
  const lock = useLock();
  return (
    <IconButton
      glyph="more"
      label={`${name}, ${spoken(state)}`}
      onPress={() => openMenu(name, state, lock)}
    />
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    list: { paddingTop: ios ? space.sm : 0, paddingBottom: space.xxl },
    ink: { color: colors.content.primary },
    muted: { color: colors.content.secondary },
    standing: {
      paddingHorizontal: space.xl,
      paddingBottom: space.sm,
      color: colors.content.secondary,
    },
    needs: { paddingTop: space.sm },
    tile: {
      width: 36,
      height: 36,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: 9,
      borderCurve: "continuous",
      backgroundColor: colors.background.inset,
    },
    badge: {
      flexDirection: "row",
      alignItems: "center",
      gap: space.xs,
      paddingHorizontal: space.xs,
    },
    badgeText: { fontWeight: "500" },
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
    toolbar: {
      paddingHorizontal: space.lg,
      paddingTop: space.xs,
      borderTopWidth: StyleSheet.hairlineWidth,
      borderTopColor: colors.line.standard,
      backgroundColor: ground(colors),
    },
    search: {
      minHeight: 40,
      marginVertical: space.xs,
      paddingHorizontal: space.md,
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
      backgroundColor: colors.background.secondary,
      borderRadius: corner.field,
      borderCurve: "continuous",
    },
    hint: { color: colors.content.secondary },
    pressed: { opacity: 0.6 },
    head: { backgroundColor: colors.background.secondary },
    headBar: {
      height: 64,
      paddingHorizontal: space.xs,
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "space-between",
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
      justifyContent: "flex-end",
    },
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
