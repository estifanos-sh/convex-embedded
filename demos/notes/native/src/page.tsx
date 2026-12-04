import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { pinned, toggle } from "$local/pins";
import { visit } from "$local/recent";
import { useMutation, useQuery } from "convex/react";
import { useContext, useEffect, useState, useSyncExternalStore, type ReactNode } from "react";
import { StyleSheet, Text, TextInput, View } from "react-native";
import {
  ScreenStackHeaderRightView,
  type ScreenStackHeaderConfigProps,
  ScreenStackItem,
} from "react-native-screens";

import { BlockList } from "./blocks";
import { Shelf } from "./bodies";
import type { Body } from "./body";
import { QueryBoundary } from "./boundary";
import { client, menus, navigator } from "./client";
import { decodeForged, decodePending, said } from "./failure";
import { Icon } from "./icon";
import { named } from "./sidebar";
import {
  icon,
  layout,
  palettes,
  radius,
  space,
  type,
  usePalette,
  useScheme,
  type Palette,
} from "./theme";
import { Banner, Chip, Empty, IconButton, Loading } from "./ui";

import { Signal } from "../../lib/signal";
import { Title } from "../../lib/title";

type Held = NonNullable<ReturnType<typeof useHeld>>;

/** The page and the space it is in, once both have answered. */
function useHeld(space: Id<"spaces">, page: Id<"pages">) {
  const held = useQuery(api.spaces.get, { id: space });
  const read = useQuery(api.pages.get, { id: page });
  if (held === undefined || read === undefined) return undefined;
  return { space: held, read };
}

/** The emoji a page icon offers, as Notion's quick picks. */
const ICONS = ["📄", "📝", "📌", "💡", "✅", "📚", "🗂️", "🚀", "🎯", "🧭"];

/**
 * One page: its icon, title, tags and lock, then its blocks, under the platform's bar (pushed on a
 * phone, with the edge swipe and Android's back) or beside the sidebar on a wide window.
 */
export function PageScreen({
  space,
  page,
  screen,
}: {
  space: Id<"spaces">;
  page: Id<"pages">;
  screen: string | null;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const held = useHeld(space, page);
  const pins = useQuery(pinned, { paginationOpts: { numItems: 64, cursor: null } });
  const favorite = pins?.page.some((row) => row._id === page) === true;
  const record = useMutation(visit);
  useEffect(() => {
    void record({ page, at: Date.now() }).catch(() => undefined);
  }, [page, record]);
  const name = held?.read === null || held === undefined ? "" : named(held.read.page);
  const actions = held === undefined || held.read === null ? null : <More held={held} />;
  const bar = (
    <PageBar favorite={favorite} name={name} page={page} space={space}>
      {actions}
    </PageBar>
  );
  const canvas = (
    <QueryBoundary fallback={(error, retry) => <Failed error={error} onRetry={retry} />}>
      {held === undefined ? (
        <Loading />
      ) : held.read === null ? (
        <Empty
          body="It was moved to the trash or deleted on another device."
          glyph="page"
          title="This page is no longer here"
        />
      ) : (
        <Canvas held={held} wide={screen === null} />
      )}
    </QueryBoundary>
  );
  if (screen === null)
    return (
      <View style={styles.pane}>
        {bar}
        {canvas}
      </View>
    );
  return (
    <ScreenStackItem
      contentStyle={styles.page}
      headerConfig={header(colors, name, {
        favorite,
        onShare: () => navigator.push({ kind: "share", space }),
        onFavorite: () => void client.mutation(toggle, { page }),
        more: actions,
      })}
      onDismissed={() => navigator.dismissed(screen)}
      screenId={screen}
    >
      {canvas}
    </ScreenStackItem>
  );
}

function header(
  colors: Palette,
  title: string,
  bar: { favorite: boolean; onShare: () => void; onFavorite: () => void; more: ReactNode },
): ScreenStackHeaderConfigProps {
  return {
    title,
    backgroundColor: colors.background.secondary,
    color: colors.content.primary,
    titleColor: colors.content.primary,
    titleFontFamily: type.family,
    hideShadow: true,
    children: (
      <ScreenStackHeaderRightView>
        <View style={{ flexDirection: "row", alignItems: "center", gap: space.xs }}>
          <IconButton glyph="invite" label="Share" onPress={bar.onShare} />
          <IconButton
            color={bar.favorite ? colors.content.accent : undefined}
            glyph={bar.favorite ? "favorited" : "favorite"}
            label={bar.favorite ? "Remove from favorites" : "Add to favorites"}
            onPress={bar.onFavorite}
          />
          {bar.more}
        </View>
      </ScreenStackHeaderRightView>
    ),
  };
}

/** The wide page's top bar: the breadcrumb, then Share, Favorite, History and more. */
function PageBar({
  space,
  page,
  name,
  favorite,
  children,
}: {
  space: Id<"spaces">;
  page: Id<"pages">;
  name: string;
  favorite: boolean;
  children: ReactNode;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const held = useQuery(api.spaces.get, { id: space });
  const home = held?.space.home;
  const homeRead = useQuery(api.pages.get, home === undefined ? "skip" : { id: home });
  const spaceTitle = homeRead === undefined || homeRead === null ? "" : named(homeRead.page);
  return (
    <View style={styles.bar}>
      {held?.space.kind === "private" ? (
        <Icon color={colors.status.sealed} name="locked" size={icon.sm} />
      ) : null}
      <Text numberOfLines={1} style={styles.crumbs}>
        {home === page ? name : `${spaceTitle} › ${name}`}
      </Text>
      <View style={styles.barActions}>
        <IconButton
          glyph="invite"
          label="Share"
          onPress={() => navigator.push({ kind: "share", space })}
        />
        <IconButton
          color={favorite ? colors.content.accent : undefined}
          glyph={favorite ? "favorited" : "favorite"}
          label={favorite ? "Remove from favorites" : "Add to favorites"}
          onPress={() => void client.mutation(toggle, { page })}
        />
        <IconButton
          glyph="history"
          label="History"
          onPress={() => navigator.push({ kind: "history", space, page })}
        />
        {children}
      </View>
    </View>
  );
}

/** The page's `…` menu: history, comments, the icon, a tag, the lock and the trash. */
function More({ held }: { held: Held }) {
  const { read, space } = held;
  if (read === null) return null;
  const { page, meta } = read;
  const editor = space.member.role !== "viewer";
  const fail = (error: unknown) =>
    menus.confirm("That didn’t work", said(error), "OK", () => undefined);
  const open = () =>
    menus.show(named(page), [
      {
        label: "History",
        glyph: "history",
        run: () => navigator.push({ kind: "history", space: page.space, page: page._id }),
      },
      {
        label: "Comments",
        glyph: "comment",
        run: () => navigator.push({ kind: "comments", space: page.space, page: page._id }),
      },
      ...(editor
        ? [
            {
              label: "Change icon",
              run: () =>
                menus.show(
                  "Icon",
                  [...ICONS, "None"].map((emoji) => ({
                    label: emoji,
                    run: () =>
                      void client
                        .mutation(api.pages.update, {
                          id: page._id,
                          icon: emoji === "None" ? null : emoji,
                        })
                        .catch(fail),
                  })),
                ),
            },
            {
              label: "Add a tag",
              run: () =>
                menus.ask({
                  title: "Add a tag",
                  placeholder: "Tag",
                  action: "Add",
                  answer: (tag) =>
                    void client
                      .mutation(api.pages.tag, { id: page._id, tag, present: true })
                      .catch(fail),
                }),
            },
            {
              label: meta?.locked === true ? "Unlock page" : "Lock page",
              glyph: "locked" as const,
              run: () =>
                void client
                  .mutation(api.pages.lock, { id: page._id, locked: meta?.locked !== true })
                  .catch(fail),
            },
            ...(space.space.home === page._id
              ? []
              : [
                  {
                    label: "Move to trash",
                    glyph: "trash" as const,
                    destructive: true,
                    run: () => {
                      navigator.closed(page._id);
                      client.mutation(api.pages.trash, { id: page._id }).catch(fail);
                    },
                  },
                ]),
          ]
        : []),
    ]);
  return <IconButton glyph="more" label="More" onPress={open} />;
}

/** The canvas: the column of the page's head and blocks, once its body has loaded. */
function Canvas({ held, wide }: { held: Held; wide: boolean }) {
  const bodies = useContext(Shelf);
  const { read, space } = held;
  if (read === null) return null;
  const body = bodies.open(space.space._id, read.page._id, space.space.kind === "private");
  return <Blocks body={body} held={held} wide={wide} />;
}

function Blocks({ body, held, wide }: { body: Body; held: Held; wide: boolean }) {
  const loaded = useSyncExternalStore(body.loaded.subscribe, body.loaded.get);
  const refused = useSyncExternalStore(body.refused.subscribe, body.refused.get);
  if (refused !== undefined) return <Sealed error={refused} />;
  if (!loaded) return <Loading />;
  return <BlockList body={body} header={<Head body={body} held={held} />} wide={wide} />;
}

/**
 * A private page this device cannot open (§8.7 Sealed, Forged): an inset row saying why, never
 * text that stands in for what it holds.
 */
function Sealed({ error }: { error: unknown }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const forged = decodeForged(error) !== undefined;
  if (!forged && decodePending(error) === undefined) throw error;
  const ink = forged ? colors.status.rejected : colors.content.secondary;
  return (
    <View style={styles.column}>
      <View
        style={[styles.sealed, forged && { backgroundColor: colors.statusBackground.rejected }]}
      >
        <Icon color={ink} name="sealed" size={icon.md} />
        <Text style={[styles.sealedText, { color: ink }]}>
          {forged
            ? "This content could not be verified."
            : "Encrypted. Unlock this device to read it, or connect to receive its key."}
        </Text>
      </View>
    </View>
  );
}

/** The page's head: its icon, its title, and the row of its tags and states. */
function Head({ body, held }: { body: Body; held: Held }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const { read, space } = held;
  const failure = useSyncExternalStore(body.failure.subscribe, body.failure.get);
  if (read === null) return null;
  const { page, meta } = read;
  const editor = space.member.role !== "viewer";
  const untag = (tag: string) =>
    menus.show(`#${tag}`, [
      {
        label: "Remove tag",
        destructive: true,
        run: () => void client.mutation(api.pages.tag, { id: page._id, tag, present: false }),
      },
    ]);
  return (
    <View style={styles.head}>
      {page.icon === undefined ? null : <Text style={styles.icon}>{page.icon}</Text>}
      <TitleField body={body} editable={editor} held={held} />
      <View style={styles.properties}>
        {space.space.kind === "private" ? (
          <Chip
            color={colors.status.sealed}
            fill={colors.statusBackground.sealed}
            glyph="locked"
            label="Private"
          />
        ) : null}
        {meta?.locked === true ? (
          <Chip
            color={colors.status.offline}
            fill={colors.statusBackground.offline}
            glyph="locked"
            label="Locked"
          />
        ) : null}
        {(meta?.tags ?? []).map((tag) => (
          <Chip key={tag} label={tag} onPress={editor ? () => untag(tag) : undefined} />
        ))}
      </View>
      {failure === null ? null : (
        <Banner action="Retry" message={failure} onPress={() => body.retry()} />
      )}
    </View>
  );
}

/**
 * The title, edited in place: a shared page's merges with every concurrent edit (`editTitle`
 * rebases onto the title its run reads), a private page's is sealed whole, and the head run decides.
 */
function TitleField({ body, held, editable }: { body: Body; held: Held; editable: boolean }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const { read, space } = held;
  const id = read?.page._id;
  const shown = read === null ? "" : (read.page.sealed ?? read.page.title);
  const sealed = space.space.kind === "private";
  const [title] = useState(
    () =>
      new Title(async (edit) => {
        if (id === undefined) return;
        if (sealed)
          await client.mutation(api.pages.sealTitle, {
            space: space.space._id,
            id,
            sealed: edit.next,
          });
        else
          await client.mutation(api.pages.editTitle, {
            id,
            title: edit.next,
            ...(edit.base === undefined ? {} : { base: edit.base }),
          });
      }, shown),
  );
  const [failed] = useState(() => new Signal(false));
  useEffect(() => title.read(shown), [shown, title]);
  const draft = useSyncExternalStore(
    (notify) => title.subscribe(notify),
    () => title.draft,
  );
  const failing = useSyncExternalStore(failed.subscribe, failed.get);
  const ahead = useSyncExternalStore(body.ahead.subscribe, body.ahead.get);
  return (
    <>
      <TextInput
        accessibilityLabel="Page title"
        autoCapitalize="sentences"
        cursorColor={colors.accent.base}
        editable={editable}
        multiline
        onBlur={() => body.blurred()}
        onChangeText={(next) => {
          if (body.hold(title.draft, next)) return;
          failed.write(false);
          title.type(next).catch(() => failed.write(true));
        }}
        onFocus={() => {
          const kept = body.release();
          if (kept !== "") title.type(title.draft + kept).catch(() => failed.write(true));
        }}
        onSubmitEditing={() => body.start()}
        placeholder="Untitled"
        placeholderTextColor={colors.content.tertiary}
        scrollEnabled={false}
        selectionColor={colors.accent.base}
        submitBehavior="submit"
        style={styles.title}
        underlineColorAndroid="transparent"
        value={draft + ahead}
      />
      {failing ? (
        <Banner
          action="Retry"
          message="The title was not saved."
          onPress={() => title.type(title.draft)}
        />
      ) : null}
    </>
  );
}

function Failed({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  const styles = sheets[useScheme()];
  return (
    <View style={styles.column}>
      <Banner action="Try again" message={said(error)} onPress={onRetry} />
    </View>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    page: { flex: 1, backgroundColor: colors.background.secondary },
    pane: { flex: 1, backgroundColor: colors.background.secondary },
    bar: {
      height: layout.bar,
      paddingLeft: space.xxl,
      paddingRight: space.sm,
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
      borderBottomWidth: StyleSheet.hairlineWidth,
      borderBottomColor: colors.line.whisper,
    },
    crumbs: {
      flex: 1,
      fontFamily: type.family,
      fontSize: type.size.label,
      fontWeight: "500",
      color: colors.content.secondary,
    },
    barActions: { flexDirection: "row", alignItems: "center", gap: space.xs },
    column: {
      width: "100%",
      maxWidth: layout.column,
      alignSelf: "center",
      padding: space.xxl,
    },
    head: { gap: space.sm, paddingTop: space.lg, paddingBottom: space.xxl },
    icon: { fontSize: 48, lineHeight: 60 },
    title: {
      paddingHorizontal: 0,
      paddingVertical: space.xs,
      fontFamily: type.family,
      fontSize: type.size.display,
      lineHeight: type.size.display * type.leading.tight,
      letterSpacing: type.size.display * type.tracking.display,
      fontWeight: "700",
      color: colors.content.primary,
      textAlignVertical: "top",
    },
    properties: { flexDirection: "row", flexWrap: "wrap", gap: space.sm },
    sealed: {
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
      padding: space.lg,
      backgroundColor: colors.background.inset,
      borderRadius: radius.small,
      borderCurve: "continuous",
    },
    sealedText: {
      flex: 1,
      fontFamily: type.family,
      fontSize: type.size.body,
      lineHeight: type.size.body * type.leading.body,
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
