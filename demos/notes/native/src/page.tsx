import { api } from "$convex/_generated/api";
import type { Id } from "$convex/_generated/dataModel";
import { holds, toggle } from "$local/pins";
import { visit } from "$local/recent";
import { useMutation, useQuery } from "convex/react";
import {
  Fragment,
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useState,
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
import { Body } from "./body";
import { QueryBoundary } from "./boundary";
import { client, menus, navigator, failures } from "./client";
import { named } from "./commands";
import { ICONS, spaceTitle, unsealed, type Space } from "../../lib/workspace";
import { detail, saying, type Failure } from "../../lib/failure";
import { called, inHistory, keptText, noticeLine, unexplained } from "../../lib/refused";
import { Icon } from "./icon";
import { Sheet } from "./screens";
import { TRASHED } from "./space";
import {
  caret,
  corner,
  ios,
  layout,
  palettes,
  space,
  text,
  usePalette,
  useScheme,
  type Palette,
} from "./theme";
import { Banner, Button, Details, Empty, Field, Group, IconButton, Loading, Row } from "./ui";
import { Together } from "./together";
import { useNow } from "./when";
import { ago } from "../../lib/when";

import { useRefusal, useSeat, useSignal } from "../../lib/hooks";

type Held = NonNullable<ReturnType<typeof useHeld>>;

/** The page and the space it is in, once both have answered. */
function useHeld(space: Id<"spaces">, page: Id<"pages">) {
  const held = useQuery(api.spaces.get, { id: space });
  const read = useQuery(api.pages.get, { id: page });
  if (held === undefined || read === undefined) return undefined;
  return { space: held, read };
}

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
      (error: unknown) => setFailure(failures.decode(error)),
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
 * The page's tags, each removable, over a field at the sheet's foot that adds one and keeps the
 * sheet open, as Comments takes its draft: on iOS a grouped list, as Reminders lists tags; on
 * Android Material input chips.
 */
export function TagsSheet({ screen, page }: { screen: string; page: Id<"pages"> }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const insets = useSafeAreaInsets();
  const read = useQuery(api.pages.get, { id: page });
  const [draft, setDraft] = useState("");
  const [failure, setFailure] = useState<Failure | null>(null);
  const tag = (name: string, present: boolean) => {
    setFailure(null);
    client
      .mutation(api.pages.tag, { id: page, tag: name, present })
      .catch((error: unknown) => setFailure(failures.decode(error)));
  };
  const add = () => {
    const name = draft.trim();
    setDraft("");
    if (name !== "") tag(name, true);
  };
  const held = [...(read?.meta?.tags ?? [])].sort();
  const footer = (
    <View style={[styles.tagFoot, { paddingBottom: insets.bottom }]}>
      <Field
        autoCapitalize="none"
        onChangeText={setDraft}
        onSubmitEditing={add}
        placeholder="Add a tag"
        returnKeyType="done"
        submitBehavior="submit"
        value={draft}
      />
    </View>
  );
  return (
    <Sheet detents={[0.4, 1]} done footer={footer} screen={screen} title="Tags">
      {failure === null ? null : (
        <Banner action="Dismiss" failure={failure} onPress={() => setFailure(null)} />
      )}
      {held.length === 0 ? null : ios ? (
        <View style={styles.tags}>
          <Group>
            {held.map((name) => (
              <Row
                key={name}
                title={name}
                trailing={
                  <IconButton
                    color={colors.content.secondary}
                    glyph="close"
                    label={`Remove ${name}`}
                    onPress={() => tag(name, false)}
                  />
                }
              />
            ))}
          </Group>
        </View>
      ) : (
        <View style={styles.chips}>
          {held.map((name) => (
            <Pressable
              accessibilityLabel={`Remove ${name}`}
              accessibilityRole="button"
              android_ripple={{ color: colors.background.hover }}
              key={name}
              onPress={() => tag(name, false)}
              style={styles.chip}
            >
              <Text style={[text.subhead, styles.ink]}>{name}</Text>
              <Icon color={colors.content.secondary} name="close" size={18} />
            </Pressable>
          ))}
        </View>
      )}
    </Sheet>
  );
}

/**
 * One page. Writing fills the screen: the title, one line saying when it was last written, then
 * the blocks. iOS: a small navigation bar (back to where it opened from, Share, History, more).
 * Android: the top app bar. A wide window shows it beside the sidebar under its own bar.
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
  const record = useMutation(visit);
  useEffect(() => {
    record({ page, at: Date.now() }).catch(fail);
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
      {/* Its own boundary: a page this device can't read renders no menu, and the canvas's
          boundary says why, never the shell's. */}
      <QueryBoundary fallback={() => null}>
        <More page={page} space={space} />
      </QueryBoundary>
    </>
  );
  const canvas = (
    <QueryBoundary fallback={(error, retry) => <Failed error={error} onRetry={retry} />}>
      <Opened page={page} space={space} wide={screen === null} />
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
  const entry = useQuery(api.spaces.get, { id: space });
  return entry === undefined ? <View style={styles.flex} /> : <CrumbName space={entry} />;
}

function CrumbName({ space }: { space: Space | undefined }) {
  const styles = sheets[useScheme()];
  const name = space === undefined ? undefined : spaceTitle(space);
  return (
    <Text numberOfLines={1} style={[text.subhead, styles.crumb]}>
      {name ?? ""}
    </Text>
  );
}

/** A write the screen asked for was refused: says why. */
function fail(error: unknown): void {
  menus.confirm("That didn’t go through", detail(failures.decode(error)), "OK", () => undefined);
}

/**
 * The page's more menu, actions on this page alone: favorite, comments, icon, tags, the lock, then
 * Trash. It reads the page and the favorites itself, so a title keystroke, which answers both
 * anew, renders this button and leaves the screen and its native header alone.
 */
function More({ page: id, space: home }: { page: Id<"pages">; space: Id<"spaces"> }) {
  const held = useHeld(home, id);
  const favorite = useQuery(holds, { page: id }) === true;
  if (held === undefined || held.read === null) return null;
  const { read, space } = held;
  const { page, meta } = read;
  const editor = space.member.role !== "viewer";
  const open = () =>
    menus.show(named(page), [
      {
        label: favorite ? "Remove from favorites" : "Add to favorites",
        glyph: favorite ? "favorited" : "favorite",
        run: () => void client.mutation(toggle, { page: page._id }).catch(fail),
      },
      {
        label: "Comments",
        glyph: "comment",
        run: () => navigator.push({ kind: "comments", space: page.space, page: page._id }),
      },
      // A locked page takes no icon or tag until it is unlocked, as Swift's `page.editable` gates them.
      ...(editor && meta?.locked !== true
        ? [
            {
              label: ios ? "Icon…" : "Icon",
              glyph: "reaction" as const,
              run: () => navigator.push({ kind: "icon", page: page._id }),
            },
            {
              label: ios ? "Tags…" : "Tags",
              glyph: "tag" as const,
              run: () => navigator.push({ kind: "tags", page: page._id }),
            },
          ]
        : []),
      ...(editor
        ? [
            {
              label: meta?.locked === true ? "Unlock" : "Lock",
              glyph: "locked" as const,
              run: () =>
                void client
                  .mutation(api.pages.lock, { id: page._id, locked: meta?.locked !== true })
                  .catch(fail),
            },
            {
              label: "Move to Trash",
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

/** The page once it and its space have answered, or what stands in its place. */
function Opened({ page, space, wide }: { page: Id<"pages">; space: Id<"spaces">; wide: boolean }) {
  const held = useHeld(space, page);
  useSeat(held?.space, fail);
  if (held === undefined) return <Loading />;
  if (held.read === null)
    return (
      <Empty
        body="It was moved to the trash or deleted on another device."
        title="This page is no longer here"
      />
    );
  return <Canvas held={held} wide={wide} />;
}

/** The canvas: the column of the page's head and blocks, once its body has loaded. */
function Canvas({ held, wide }: { held: Held; wide: boolean }) {
  const { read } = held;
  if (read === null) return null;
  // docs/spec/fields/sealed.yaml, Delivered: a title this device holds no key to open reads as
  // its envelope, so the page opens nothing.
  if (unsealed(read.page.title) === undefined) return <Sealed forged={false} />;
  return <Bodied key={read.page._id} held={held} page={read.page._id} wide={wide} />;
}

/** The page's body, read while the screen shows it and closed when it goes. */
function Bodied({ held, page, wide }: { held: Held; page: Id<"pages">; wide: boolean }) {
  const space = held.space.space._id;
  const [body, setBody] = useState<Body | undefined>(undefined);
  useEffect(() => {
    const opened = Body.open(space, page);
    setBody(opened);
    return () => opened.close();
  }, [space, page]);
  if (body === undefined) return <Loading />;
  return <Blocks body={body} held={held} wide={wide} />;
}

function Blocks({ body, held, wide }: { body: Body; held: Held; wide: boolean }) {
  const phase = useSignal(body.phase);
  // The header keeps its identity while the space does, so a title's keystroke, which answers
  // `pages:get` anew, leaves the list unrendered: the head reads the page itself.
  const header = useMemo(() => <Head body={body} space={held.space} />, [body, held.space]);
  if (phase.kind === "refused") {
    const code = failures.code(phase.error);
    if (code !== "EMBEDDED_SEALED") throw phase.error;
    return <Sealed forged />;
  }
  if (phase.kind === "asked") return <Loading />;
  return <BlockList body={body} header={header} wide={wide} />;
}

/**
 * A private page this device cannot open (§8.7 Sealed, Forged): one line saying why, never text
 * that stands in for what it holds.
 */
function Sealed({ forged }: { forged: boolean }) {
  const styles = sheets[useScheme()];
  const colors = usePalette();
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
  const failure = useRefusal(body);
  if (read === undefined || read === null) return null;
  const editor = space.member.role !== "viewer";
  return (
    <View style={styles.head}>
      {read.page.icon === undefined ? null : <Text style={styles.icon}>{read.page.icon}</Text>}
      <LeadField body={body} editable={editor} />
      <Meta page={read} space={space} />
      <Together me={space.member.user} space={space.space._id} />
      <Refusal page={body.page} space={space.space._id} />
      {failure === null ? null : (
        <View style={styles.failure}>
          <Banner action="Try again" failure={failure} onPress={() => body.retry()} />
        </View>
      )}
    </View>
  );
}

/**
 * The page's card of Home's "Not saved" (`rev:notice`), while it shows, as the web, Swift and
 * Android pages show it: a refused title or setting opens History, where it is kept; a refused
 * block edit shows the text it kept, selectable to copy. Dismiss clears this banner and Home's card
 * alike.
 */
function Refusal({ page, space }: { page: Id<"pages">; space: Id<"spaces"> }) {
  const styles = sheets[useScheme()];
  const dismiss = useMutation(api.rev.dismiss);
  const notice = useQuery(api.rev.notice, { place: page });
  if (notice === undefined || notice === null) return null;
  const kept = keptText(notice);
  const code = unexplained(called(notice));
  return (
    <View style={styles.failure}>
      <Banner
        action={inHistory(notice) ? "Review" : undefined}
        failure={saying(`Your edit wasn’t saved. ${noticeLine(notice)}`)}
        onPress={() => navigator.push({ kind: "history", space, page })}
      />
      {kept === undefined ? null : (
        <Text selectable style={text.body}>
          {kept}
        </Text>
      )}
      {code === undefined ? null : <Details code={code} />}
      <Button
        kind="plain"
        label="Dismiss"
        onPress={() => void dismiss({ revId: notice.revId }).catch(fail)}
      />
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
  const now = useNow();
  const { meta } = read;
  const edited =
    last === undefined || last === null
      ? null
      : `Edited ${ago(last.at, now)}${last.by === null ? "" : ` by ${last.by}`}`;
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
          <Text style={styles.tag}>{tag}</Text>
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
  const lines = useSignal(lead.lines);
  const failed = useSignal(lead.failed);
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
        onSelectionChange={({ nativeEvent }) =>
          lead.select(nativeEvent.selection.start, nativeEvent.selection.end)
        }
        onSubmitEditing={() => lead.enter()}
        placeholder="Untitled"
        placeholderTextColor={colors.content.secondary}
        ref={attach}
        scrollEnabled={false}
        {...caret(colors)}
        style={[text.page, styles.title]}
        submitBehavior="submit"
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
      <Banner action="Try again" failure={failures.decode(error)} onPress={onRetry} />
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
    tags: { paddingTop: space.md },
    chips: {
      flexDirection: "row",
      flexWrap: "wrap",
      gap: space.sm,
      paddingHorizontal: space.xl,
      paddingTop: space.sm,
    },
    /** Material 3's input chip: 32 high, a small corner, an outline. */
    chip: {
      height: 32,
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
      paddingLeft: space.md,
      paddingRight: space.sm,
      borderRadius: 8,
      borderWidth: 1,
      borderColor: colors.line.emphasis,
      overflow: "hidden",
    },
    tagFoot: { paddingHorizontal: space.lg, paddingTop: space.sm, marginBottom: space.sm },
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
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
