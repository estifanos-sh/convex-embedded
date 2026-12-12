import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { pinned, toggle } from "$local/pins";
import { visit } from "$local/recent";
import { useMutation, usePaginatedQuery, useQuery } from "convex/react";
import {
  Fragment,
  memo,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useState,
  useSyncExternalStore,
  type ComponentRef,
  type ReactNode,
} from "react";
import { Pressable, StyleSheet, Text, TextInput, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import {
  ScreenStackHeaderRightView,
  type ScreenStackHeaderConfigProps,
  ScreenStackItem,
} from "react-native-screens";

import { BlockList, spans } from "./blocks";
import { Shelf } from "./bodies";
import type { Body } from "./body";
import { QueryBoundary } from "./boundary";
import { client, menus, navigator } from "./client";
import { createPage, named } from "./commands";
import { decodeFailure, decodeForged, decodeUnheld, detail, saying, type Failure } from "./failure";
import { Icon, type Sense } from "./icon";
import { Sheet } from "./screens";
import { TRASHED } from "./space";
import { useSpaceName } from "./space-name";
import {
  caret,
  corner,
  ground,
  icon,
  ios,
  layout,
  palettes,
  space,
  text,
  usePalette,
  useScheme,
  type Palette,
} from "./theme";
import { Banner, Button, Empty, IconButton, Loading } from "./ui";
import { Together } from "./together";
import { ago } from "./when";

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

/** The icons a page can take, as one grid of choices, and None once it has one. */
export function IconSheet({ screen, page }: { screen: string; page: Id<"pages"> }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const read = useQuery(api.pages.get, { id: page });
  const [failure, setFailure] = useState<Failure | null>(null);
  const current = read?.page.icon;
  const choose = (icon: string | null) =>
    void client.mutation(api.pages.update, { id: page, icon }).then(
      () => navigator.dismissed(screen),
      (error: unknown) => setFailure(decodeFailure(error)),
    );
  return (
    <Sheet detents={[0.4, 1]} done screen={screen} title="Icon">
      {failure === null ? null : <Banner failure={failure} />}
      <View style={styles.icons}>
        {ICONS.map((emoji) => (
          <Pressable
            accessibilityLabel={emoji}
            accessibilityRole="button"
            accessibilityState={{ selected: emoji === current }}
            android_ripple={{ color: colors.background.hover, borderless: true }}
            key={emoji}
            onPress={() => choose(emoji)}
            style={({ pressed }) => [
              styles.iconCell,
              emoji === current && styles.iconChosen,
              ios && pressed && styles.iconPressed,
            ]}
          >
            <Text style={styles.iconEmoji}>{emoji}</Text>
          </Pressable>
        ))}
      </View>
      {current === undefined ? null : (
        <View style={styles.iconNone}>
          <Button kind="plain" label="Remove icon" onPress={() => choose(null)} />
        </View>
      )}
    </Sheet>
  );
}

/**
 * One page. Writing fills the screen: the title, one line saying when it was last written, then
 * the blocks. iOS: a small navigation bar (back to where it opened from, Share, History, more) and
 * a toolbar while nothing is being typed. Android: the top app bar and a bottom app
 * bar with its small FAB. A wide window shows it beside the sidebar under its own bar.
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
  const insets = useSafeAreaInsets();
  const held = useHeld(space, page);
  const pins = useQuery(pinned, { paginationOpts: { numItems: 64, cursor: null } });
  const favorite = pins?.page.some((row) => row._id === page) === true;
  const record = useMutation(visit);
  useEffect(() => {
    void record({ page, at: Date.now() }).catch(() => undefined);
  }, [page, record]);
  const actions = (
    <>
      <IconButton
        glyph="share"
        label="Share"
        onPress={() => navigator.push({ kind: "share", space })}
      />
      <IconButton
        glyph="history"
        label="History"
        onPress={() => navigator.push({ kind: "history", space, page })}
      />
      {held === undefined || held.read === null ? null : <More favorite={favorite} held={held} />}
    </>
  );
  const canvas = (
    <QueryBoundary fallback={(error, retry) => <Failed error={error} onRetry={retry} />}>
      {held === undefined ? (
        <Loading />
      ) : held.read === null ? (
        <Empty
          body="It was moved to the trash or deleted on another device."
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
        <View style={styles.bar}>
          <Crumb space={space} />
          <View style={styles.barActions}>{actions}</View>
        </View>
        {canvas}
      </View>
    );
  return (
    <ScreenStackItem
      contentStyle={styles.page}
      headerConfig={header(colors, actions)}
      onDismissed={() => navigator.dismissed(screen)}
      screenId={screen}
    >
      {ios ? null : (
        <View style={[styles.topBar, { paddingTop: insets.top }]}>
          <IconButton
            glyph="back"
            label="Back"
            onPress={() => navigator.dismissed(screen)}
            size={24}
          />
          <View style={styles.barActions}>{actions}</View>
        </View>
      )}
      {canvas}
    </ScreenStackItem>
  );
}

function header(colors: Palette, actions: ReactNode): ScreenStackHeaderConfigProps {
  if (!ios) return { hidden: true };
  return {
    title: "",
    backgroundColor: colors.background.secondary,
    color: colors.content.primary,
    hideShadow: true,
    children: (
      <ScreenStackHeaderRightView>
        <View style={{ flexDirection: "row", alignItems: "center", gap: space.lg }}>{actions}</View>
      </ScreenStackHeaderRightView>
    ),
  };
}

/** The wide page's crumb: the space it is in. */
function Crumb({ space }: { space: Id<"spaces"> }) {
  const styles = sheets[useScheme()];
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 32 });
  const entry = spaces.results.find((each) => each.space._id === space);
  return entry === undefined ? <View style={styles.flex} /> : <CrumbName space={entry} />;
}

function CrumbName({ space }: { space: Parameters<typeof useSpaceName>[0] }) {
  const styles = sheets[useScheme()];
  const name = useSpaceName(space);
  return (
    <Text numberOfLines={1} style={[text.subhead, styles.crumb]}>
      {name ?? ""}
    </Text>
  );
}

/** The page's more menu: favorite, comments, the icon, a version, a tag, the lock and the trash. */
function More({ held, favorite }: { held: Held; favorite: boolean }) {
  const { read, space } = held;
  if (read === null) return null;
  const { page, meta } = read;
  const editor = space.member.role !== "viewer";
  const fail = (error: unknown) =>
    menus.confirm("That didn’t work", detail(decodeFailure(error)), "OK", () => undefined);
  const open = () =>
    menus.show(named(page), [
      {
        label: favorite ? "Remove from favorites" : "Add to favorites",
        glyph: favorite ? "favorited" : "favorite",
        run: () => void client.mutation(toggle, { page: page._id }),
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
              run: () => navigator.push({ kind: "icon", page: page._id }),
            },
            {
              label: "Save a version",
              glyph: "history" as const,
              run: () => void client.mutation(api.rev.create, { id: page._id }).catch(fail),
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
  // The header keeps its identity while the space does, so a title's keystroke, which answers
  // `pages:get` anew, leaves the list unrendered: the head reads the page itself.
  const header = useMemo(() => <Head body={body} space={held.space} />, [body, held.space]);
  if (refused !== undefined) return <Sealed error={refused} />;
  if (!loaded) return <Loading />;
  const editor = held.space.member.role !== "viewer";
  return (
    <>
      <BlockList body={body} header={header} wide={wide} />
      {editor ? <Idle body={body} held={held} wide={wide} /> : null}
    </>
  );
}

/** The tools, while no block has the caret or is selected. */
function Idle({ body, held, wide }: { body: Body; held: Held; wide: boolean }) {
  const focused = useSyncExternalStore(body.focused.subscribe, body.focused.get);
  const selected = useSyncExternalStore(body.selected.subscribe, () => body.selected.get().size);
  if (focused !== null || selected > 0) return null;
  return <Tools body={body} held={held} wide={wide} />;
}

/**
 * The tools while nothing is being typed: write at the end, add a photo, and a new page in this
 * space. iOS sets them in a plain toolbar; Android in a bottom app bar beside its small FAB.
 */
function Tools({ body, held, wide }: { body: Body; held: Held; wide: boolean }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const spaces = usePaginatedQuery(api.spaces.list, {}, { initialNumItems: 32 });
  const entry = spaces.results.find((each) => each.space._id === held.space.space._id);
  const tools: readonly { glyph: Sense; label: string; run: () => void }[] = [
    { glyph: "text", label: "Write at the end", run: () => body.append() },
    { glyph: "camera", label: "Add a photo", run: () => void body.pick() },
  ];
  const compose = () => {
    if (entry !== undefined) void createPage(entry, null, wide);
  };
  if (!ios)
    return (
      <View style={[styles.bottomBar, { paddingBottom: insets.bottom }]}>
        <View style={styles.cluster}>
          {tools.map((tool) => (
            <IconButton
              glyph={tool.glyph}
              key={tool.label}
              label={tool.label}
              onPress={tool.run}
              size={24}
            />
          ))}
        </View>
        <Pressable
          accessibilityLabel="New page"
          accessibilityRole="button"
          android_ripple={{ color: colors.background.hover }}
          onPress={compose}
          style={styles.smallFab}
        >
          <Icon color={colors.content.onAccent} name="compose" size={icon.xl} />
        </Pressable>
      </View>
    );
  return (
    <View style={[styles.toolbar, { paddingBottom: insets.bottom }]}>
      <View style={styles.cluster}>
        {tools.map((tool) => (
          <IconButton glyph={tool.glyph} key={tool.label} label={tool.label} onPress={tool.run} />
        ))}
      </View>
      <IconButton glyph="compose" label="New page" onPress={compose} />
    </View>
  );
}

/**
 * A private page this device cannot open (§8.7 Sealed, Forged): one line saying why, never text
 * that stands in for what it holds.
 */
function Sealed({ error }: { error: unknown }) {
  const styles = sheets[useScheme()];
  const colors = usePalette();
  const forged = decodeForged(error) !== undefined;
  if (!forged && decodeUnheld(error) === undefined) throw error;
  return (
    <View style={styles.column}>
      <Text
        style={[text.prose, { color: forged ? colors.content.error : colors.content.secondary }]}
      >
        {forged
          ? "This page’s content couldn’t be verified, so it isn’t shown. Ask whoever wrote it to save it again."
          : "This page is sealed. It opens once one of your devices adds this one, or once this device is back online."}
      </Text>
    </View>
  );
}

/** The page's head: its icon, its title and first line, then when it was written and its state. */
function Head({ body, space }: { body: Body; space: Held["space"] }) {
  const styles = sheets[useScheme()];
  const read = useQuery(api.pages.get, { id: body.page });
  const failure = useSyncExternalStore(body.save.subscribe, () => {
    const save = body.save.get();
    return save.kind === "failed" ? save.failure : null;
  });
  if (read === undefined || read === null) return null;
  const editor = space.member.role !== "viewer";
  return (
    <View style={styles.head}>
      {read.page.icon === undefined ? null : <Text style={styles.icon}>{read.page.icon}</Text>}
      <LeadField body={body} editable={editor} />
      <Meta page={read} space={space} />
      <Together me={space.member.user} space={space.space._id} />
      {failure === null ? null : (
        <View style={styles.failure}>
          <Banner action="Try again" failure={failure} onPress={() => body.retry()} />
        </View>
      )}
    </View>
  );
}

/**
 * The line under the title: when the page was written and by whom, its states and tags. Its own
 * component, since `pages:edited` answers anew on each keystroke in any of the page's blocks.
 */
function Meta({ page: read, space }: { page: NonNullable<Held["read"]>; space: Held["space"] }) {
  const styles = sheets[useScheme()];
  const last = useQuery(api.pages.edited, { id: read.page._id });
  const { page, meta } = read;
  const editor = space.member.role !== "viewer";
  const edited =
    last === undefined || last === null
      ? null
      : `Edited ${ago(last.at, Date.now())}${last.by === null ? "" : ` by ${last.by}`}`;
  const untag = (tag: string) =>
    menus.show(tag, [
      {
        label: "Remove tag",
        destructive: true,
        run: () => void client.mutation(api.pages.tag, { id: page._id, tag, present: false }),
      },
    ]);
  const states = [
    space.space.kind === "private" ? "Private" : null,
    meta?.locked === true ? "Locked" : null,
    space.member.role === "viewer" ? "You can read this page" : null,
  ].filter((each) => each !== null);
  return (
    <Text style={[text.footnote, styles.meta]}>
      {[edited, ...states].filter((each) => each !== null).join(". ")}
      {(meta?.tags ?? []).map((tag) => (
        <Fragment key={tag}>
          {". "}
          <Text onPress={editor ? () => untag(tag) : undefined} style={styles.tag}>
            {tag}
          </Text>
        </Fragment>
      ))}
    </Text>
  );
}

/**
 * The title and the page's first block of text, one field ({@link Lead}): a shared page's title
 * merges with every concurrent edit (`editTitle` rebases onto the title its run reads), a private
 * page's is sealed whole, and the head run decides.
 */
const LeadField = memo(function LeadField({ body, editable }: { body: Body; editable: boolean }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const { lead } = body;
  const lines = useSyncExternalStore(lead.lines.subscribe, lead.lines.get);
  const failed = useSyncExternalStore(lead.failed.subscribe, lead.failed.get);
  const attach = useCallback(
    (input: ComponentRef<typeof TextInput> | null) => lead.attach(input),
    [lead],
  );
  useLayoutEffect(() => lead.place(), [lead, lines]);
  const { title, line } = lines;
  const shown = useMemo(() => (line === undefined ? null : spans(colors, line, 0)), [colors, line]);
  return (
    <>
      <TextInput
        accessibilityLabel="Page title"
        autoCapitalize="sentences"
        editable={editable}
        multiline
        onBlur={() => lead.focused(false)}
        onChangeText={(next) => lead.change(next)}
        onFocus={() => lead.focused(true)}
        onSelectionChange={({ nativeEvent }) => lead.select(nativeEvent.selection.start)}
        placeholder="Untitled"
        placeholderTextColor={colors.content.secondary}
        ref={attach}
        scrollEnabled={false}
        {...caret(colors)}
        style={[text.page, styles.title]}
        underlineColorAndroid="transparent"
      >
        <Text style={[text.page, styles.ink]}>{shown === null ? title : `${title}\n`}</Text>
        {shown === null ? null : <Text style={[styles.lead, text.prose, styles.ink]}>{shown}</Text>}
      </TextInput>
      {failed ? (
        <Banner
          action="Try again"
          failure={saying("The title wasn’t saved.")}
          onPress={() => lead.retry()}
        />
      ) : null}
    </>
  );
});

function Failed({ error, onRetry }: { error: unknown; onRetry: () => void }) {
  const styles = sheets[useScheme()];
  return (
    <View style={styles.column}>
      <Banner action="Try again" failure={decodeFailure(error)} onPress={onRetry} />
    </View>
  );
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    flex: { flex: 1 },
    icons: {
      flexDirection: "row",
      flexWrap: "wrap",
      justifyContent: "center",
      gap: space.sm,
      paddingHorizontal: space.lg,
      paddingTop: space.md,
    },
    iconCell: {
      width: 56,
      height: 56,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: ios ? corner.card : 28,
      borderCurve: "continuous",
    },
    iconChosen: { backgroundColor: colors.background.selected },
    iconPressed: { backgroundColor: colors.background.hover },
    iconEmoji: { fontSize: 30 },
    iconNone: { alignItems: "center", paddingTop: space.md },
    ink: { color: colors.content.primary },
    /** The line under the title, which would take the title's weight and tracking from the field. */
    lead: { fontWeight: "400", letterSpacing: 0 },
    page: { flex: 1, backgroundColor: colors.background.secondary },
    pane: { flex: 1, backgroundColor: colors.background.secondary },
    bar: {
      height: layout.bar,
      paddingLeft: space.xxl,
      paddingRight: space.md,
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
    },
    topBar: {
      minHeight: 64,
      paddingHorizontal: space.xs,
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "space-between",
      backgroundColor: colors.background.secondary,
    },
    crumb: { flex: 1, color: colors.content.secondary },
    barActions: { flexDirection: "row", alignItems: "center", gap: space.lg },
    column: {
      width: "100%",
      maxWidth: layout.column,
      alignSelf: "center",
      padding: space.xxl,
    },
    head: { paddingTop: space.sm, paddingBottom: space.md, paddingHorizontal: space.sm },
    icon: { fontSize: 44, lineHeight: 56 },
    title: {
      paddingHorizontal: 0,
      paddingVertical: 0,
      color: colors.content.primary,
      textAlignVertical: "top",
    },
    meta: { marginTop: space.xs, color: colors.content.secondary },
    tag: { color: colors.content.primary, fontWeight: "500" },
    failure: { marginTop: space.md, marginHorizontal: -space.lg },
    toolbar: {
      paddingHorizontal: space.lg,
      paddingTop: space.xs,
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "space-between",
      borderTopWidth: StyleSheet.hairlineWidth,
      borderTopColor: colors.line.standard,
      backgroundColor: ground(colors),
    },
    bottomBar: {
      minHeight: 80,
      paddingLeft: space.sm,
      paddingRight: space.lg,
      flexDirection: "row",
      alignItems: "center",
      justifyContent: "space-between",
      backgroundColor: colors.background.tertiary,
    },
    cluster: { flexDirection: "row", gap: space.xs },
    smallFab: {
      width: 56,
      height: 56,
      alignItems: "center",
      justifyContent: "center",
      overflow: "hidden",
      borderRadius: corner.card,
      backgroundColor: colors.accent.base,
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
