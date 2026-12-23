import { api } from "$convex/_generated/api";
import { useQuery } from "convex/react";
import * as Haptics from "expo-haptics";
import { SymbolView, type SymbolViewProps } from "expo-symbols";
import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type ComponentRef,
  type ReactElement,
} from "react";
import {
  ActivityIndicator,
  FlatList,
  Image,
  Keyboard,
  Linking,
  Modal,
  Pressable,
  ScrollView,
  Share,
  StyleSheet,
  Text,
  TextInput,
  View,
  type GestureResponderEvent,
  type ListRenderItem,
  type TextStyle,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

import { decodeFileToken } from "../../lib/blocks";
import {
  type Block,
  type BlockId,
  type Body,
  type Drag,
  type Entry,
  type Row,
  type View as Shown,
} from "./body";
import { device } from "./device";
import { Icon } from "./icon";
import {
  caret,
  ios,
  layout,
  mono,
  palettes,
  space,
  text,
  usePalette,
  useScheme,
  type Palette,
} from "./theme";

/** The editor's own sizes: its text at the platform's reading size, three heading levels. */
const prose = text.prose.fontSize ?? 17;
const heading: Readonly<Record<"h1" | "h2" | "h3", TextStyle>> = ios
  ? {
      h1: { fontSize: 24, lineHeight: 30, fontWeight: "700" },
      h2: { fontSize: 20, lineHeight: 25, fontWeight: "600" },
      h3: { fontSize: 17, lineHeight: 22, fontWeight: "600" },
    }
  : {
      h1: { fontSize: 24, lineHeight: 32, fontWeight: "400" },
      h2: { fontSize: 22, lineHeight: 28, fontWeight: "400" },
      h3: { fontSize: 16, lineHeight: 24, fontWeight: "500" },
    };
const small = text.footnote.fontSize ?? 13;
const radius = { small: 8 };
/** The keyboard bar's pill height, as Swift's (`Bars.swift`, `KeyStrip.pill`). */
const PILL = 36;

import { matching, solid } from "../../lib/kinds";
import { utf16, type Rich } from "../../lib/rich";
import { decodeColor } from "../../lib/theme";
import { useSignal } from "../../lib/hooks";

type Glyph = Extract<SymbolViewProps["name"], { ios?: unknown }>;
const INDENT = 22;
/** The grip's gutter, left of the page column, so every block's text aligns with the title. */
const GUTTER = 20;

type BlockEntry = Extract<Entry, { kind: "block" }>;
type UploadEntry = Extract<Entry, { kind: "upload" }>;

function markStyle(colors: Palette, marks: ReadonlyMap<string, unknown>): TextStyle {
  const link = typeof marks.get("link") === "string";
  const underline = marks.get("underline") === true || link;
  const strike = marks.get("strike") === true;
  const code = marks.get("code") === true;
  const text = decodeColor(marks.get("textColor"));
  const background = decodeColor(marks.get("backgroundColor"));
  return {
    ...(marks.get("bold") === true ? { fontWeight: "700" } : {}),
    ...(marks.get("italic") === true ? { fontStyle: "italic" } : {}),
    ...(underline || strike
      ? {
          textDecorationLine:
            underline && strike
              ? "underline line-through"
              : underline
                ? "underline"
                : "line-through",
        }
      : {}),
    ...(code ? { fontFamily: mono, backgroundColor: colors.background.inset } : {}),
    ...(link ? { textDecorationColor: colors.content.secondary } : {}),
    ...(text === undefined ? {} : { color: colors.mark[text] }),
    ...(background === undefined ? {} : { backgroundColor: colors.wash[background] }),
  };
}

export function spans(colors: Palette, rich: Rich, epoch: number): ReactElement[] | string {
  const { text, marks } = rich;
  if (marks.length === 0 && epoch === 0) return text;
  const cuts = new Set([0, text.length]);
  const spansOf = marks.map((mark) => ({
    from: utf16(text, mark.from),
    to: utf16(text, mark.to),
    mark,
  }));
  for (const { from, to } of spansOf) cuts.add(from).add(to);
  const sorted = [...cuts].sort((left, right) => left - right);
  const out: ReactElement[] = [];
  for (let at = 0; at < sorted.length - 1; at++) {
    const from = sorted[at] ?? 0;
    const to = sorted[at + 1] ?? 0;
    if (to <= from) continue;
    const active = new Map<string, unknown>();
    for (const span of spansOf)
      if (span.from <= from && span.to >= to) active.set(span.mark.key, span.mark.value);
    out.push(
      <Text
        key={`${epoch}:${from}`}
        style={active.size === 0 ? undefined : markStyle(colors, active)}
      >
        {text.slice(from, to)}
      </Text>,
    );
  }
  return out;
}

function kindStyle(styles: Sheet, row: Pick<Row, "type" | "props">): TextStyle | undefined {
  if (row.type === "heading") {
    const level = Number(row.props.level ?? 1);
    return level === 1 ? styles.h1 : level === 2 ? styles.h2 : styles.h3;
  }
  if (row.type === "codeBlock") return styles.code;
  if (row.type === "checkListItem" && row.props.checked === true) return styles.checked;
  return undefined;
}

function placeholder(row: Row, focused: boolean): string | undefined {
  if (row.type === "heading") return `Heading ${Number(row.props.level ?? 1)}`;
  if (!focused) return undefined;
  if (row.type === "paragraph") return undefined;
  if (row.type === "codeBlock") return "Code";
  if (row.type === "quote") return "Quote";
  if (row.type === "callout") return "Callout";
  if (row.type === "checkListItem") return "To-do";
  return "List";
}

function Symbol({ name, size = 18, color }: { name: Glyph; size?: number; color?: string }) {
  const colors = usePalette();
  return <SymbolView name={name} size={size} tintColor={color ?? colors.content.secondary} />;
}

// Its props are the body and the block's id alone, so a keystroke's new view leaves it unrendered.
const Handle = memo(function Handle({ body, id }: { body: Body; id: BlockId }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const subscribe = useCallback(
    (listener: () => void) => {
      const ends = [body.focused, body.selected, body.drag].map((signal) =>
        signal.subscribe(listener),
      );
      return () => ends.forEach((end) => end());
    },
    [body],
  );
  const shown = useSyncExternalStore(subscribe, () => {
    const drag = body.drag.get();
    return (
      body.focused.get() === id ||
      body.selected.get().has(id) ||
      (drag.kind !== "none" && drag.id === id)
    );
  });
  const start = useRef<number | null>(null);
  const grant = useCallback(
    (event: GestureResponderEvent) => {
      start.current = event.nativeEvent.pageY;
      body.lift(id);
    },
    [body, id],
  );
  const move = useCallback(
    (event: GestureResponderEvent) => {
      if (start.current === null) return;
      const dy = event.nativeEvent.pageY - start.current;
      const still = body.drag.get().kind === "held";
      if (still && Math.abs(dy) < 6) return;
      if (still) void Haptics.impactAsync(Haptics.ImpactFeedbackStyle.Medium);
      body.over(dy);
    },
    [body],
  );
  const release = useCallback(() => {
    start.current = null;
    const { kind } = body.drag.get();
    if (kind === "moved" || kind === "over") {
      body.drop();
      return;
    }
    body.release();
    Keyboard.dismiss();
    if (ios) void Haptics.selectionAsync();
    body.flip(id);
  }, [body, id]);
  const end = useCallback(() => {
    start.current = null;
    body.drop();
  }, [body]);
  return (
    <View
      accessibilityHint="Tap to select, drag to move"
      accessibilityLabel="Block handle"
      hitSlop={6}
      onResponderGrant={grant}
      onResponderMove={move}
      onResponderRelease={release}
      onResponderTerminate={end}
      onResponderTerminationRequest={() => false}
      onStartShouldSetResponder={() => true}
      style={[styles.handle, !shown && styles.hidden]}
    >
      <Icon color={colors.content.tertiary} name="drag" size={16} />
    </View>
  );
});

function dragOf(drag: Drag, id: BlockId, first: boolean): string {
  if (drag.kind === "none" || drag.kind === "held") return "";
  if (drag.id === id) return "lifted";
  if (drag.kind !== "over") return "";
  if (drag.after === id) return "below";
  if (drag.after === null && first) return "above";
  return "";
}

const BlockRow = memo(function BlockRow({
  body,
  entry,
  first,
}: {
  body: Body;
  entry: BlockEntry;
  first: boolean;
}) {
  const block = body.block(entry.id);
  return block === undefined ? null : (
    <Shown body={body} block={block} entry={entry} first={first} />
  );
});

function Shown({
  body,
  block,
  entry,
  first,
}: {
  body: Body;
  block: Block;
  entry: BlockEntry;
  first: boolean;
}) {
  const styles = sheets[useScheme()];
  const view = useSignal(block.view);
  const selected = useSyncExternalStore(body.selected.subscribe, () =>
    body.selected.get().has(block.id),
  );
  const drag = useSyncExternalStore(body.drag.subscribe, () =>
    dragOf(body.drag.get(), block.id, first),
  );
  const measured = useCallback(
    (event: { nativeEvent: { layout: { height: number } } }) => {
      body.heights.set(entry.key, event.nativeEvent.layout.height);
    },
    [body, entry.key],
  );
  const { row } = view;
  return (
    <View
      onLayout={measured}
      style={[
        styles.row,
        { paddingLeft: entry.depth * INDENT },
        selected && styles.selected,
        drag === "lifted" && styles.lifted,
      ]}
    >
      {drag === "above" ? <View style={[styles.drop, styles.dropAbove]} /> : null}
      <Handle body={body} id={block.id} />
      <View style={styles.content}>
        {solid.has(row.type) ? (
          <Media body={body} id={block.id} row={row} />
        ) : (
          <Typed body={body} block={block} entry={entry} view={view} />
        )}
      </View>
      {drag === "below" ? (
        <View style={[styles.drop, styles.dropBelow, { left: GUTTER + entry.depth * INDENT }]} />
      ) : null}
    </View>
  );
}

function Marker({ body, row, entry }: { body: Body; row: Row; entry: BlockEntry }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const folded = useSyncExternalStore(body.folded.subscribe, () => body.folded.get().has(entry.id));
  if (row.type === "bulletListItem")
    return <Text style={styles.bullet}>{["•", "◦", "▪"][entry.depth % 3]}</Text>;
  if (row.type === "numberedListItem") return <Text style={styles.number}>{entry.number}.</Text>;
  if (row.type === "checkListItem") {
    const checked = row.props.checked === true;
    return (
      <Pressable
        accessibilityRole="checkbox"
        accessibilityState={{ checked }}
        hitSlop={8}
        onPress={() => {
          if (ios) void Haptics.selectionAsync();
          body.check(entry.id);
        }}
        style={styles.marker}
      >
        <Symbol
          color={checked ? colors.content.primary : colors.content.secondary}
          name={
            checked
              ? { ios: "checkmark.circle.fill", android: "check_box" }
              : { ios: "circle", android: "check_box_outline_blank" }
          }
          size={22}
        />
      </Pressable>
    );
  }
  if (row.type === "toggleListItem")
    return (
      <Pressable
        accessibilityLabel={folded ? "Show children" : "Hide children"}
        accessibilityRole="button"
        hitSlop={8}
        onPress={() => body.toggle(entry.id)}
        style={[styles.marker, !folded && styles.open]}
      >
        <Symbol name={{ ios: "chevron.right", android: "chevron_right" }} size={14} />
      </Pressable>
    );
  if (row.type === "callout")
    return (
      <View style={styles.marker}>
        <Symbol
          color={colors.content.secondary}
          name={{ ios: "lightbulb", android: "lightbulb" }}
          size={18}
        />
      </View>
    );
  return null;
}

function Typed({
  body,
  block,
  entry,
  view,
}: {
  body: Body;
  block: Block;
  entry: BlockEntry;
  view: Shown;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const focused = useSyncExternalStore(
    body.focused.subscribe,
    () => body.focused.get() === block.id,
  );
  const { row, rich, epoch } = view;
  const children = useMemo(() => spans(colors, rich, epoch), [colors, rich, epoch]);
  const attach = useCallback(
    (input: ComponentRef<typeof TextInput> | null) => body.attach(block, input),
    [body, block],
  );
  useLayoutEffect(() => block.rendered(rich), [block, rich]);
  useEffect(() => {
    if (!focused || ios) return;
    const pressed = device.addListener("backspace", () => {
      if (block.selection.start === 0 && block.selection.end === 0) body.backspace(block);
    });
    return () => pressed.remove();
  }, [body, block, focused]);
  const code = row.type === "codeBlock";
  const input = (
    <TextInput
      accessibilityLabel={row.type}
      autoCapitalize="sentences"
      autoCorrect={!code}
      multiline
      onBlur={() => body.focusChanged(block, false)}
      onChangeText={(text) => body.changed(block, text)}
      onFocus={() => body.focusChanged(block, true)}
      onKeyPress={({ nativeEvent }) => {
        if (nativeEvent.key !== "Backspace") return;
        if (block.selection.start === 0 && block.selection.end === 0) body.backspace(block);
      }}
      onSelectionChange={({ nativeEvent }) => body.selectionChanged(block, nativeEvent.selection)}
      onSubmitEditing={() => body.enter(block, block.selection)}
      placeholder={placeholder(row, focused)}
      placeholderTextColor={colors.content.secondary}
      ref={attach}
      scrollEnabled={false}
      {...caret(colors)}
      spellCheck={!code}
      submitBehavior={code ? "newline" : "submit"}
      style={[styles.input, kindStyle(styles, row)]}
      underlineColorAndroid="transparent"
    >
      {children}
    </TextInput>
  );
  if (row.type === "quote")
    return (
      <View style={styles.quote}>
        <View style={styles.stripes}>
          <View style={[styles.stripe, { backgroundColor: colors.line.emphasis }]} />
        </View>
        {input}
      </View>
    );
  if (code) return <View style={styles.codeBox}>{input}</View>;
  const marker = <Marker body={body} entry={entry} row={row} />;
  if (row.type === "callout")
    return (
      <View style={[styles.line, styles.callout]}>
        {marker}
        {input}
      </View>
    );
  return (
    <View style={styles.line}>
      {marker}
      {input}
    </View>
  );
}

function reachable(uri: string): string {
  return ios
    ? uri
    : uri.replace(/^(https?):\/\/(127\.0\.0\.1|localhost)(?=[:/]|$)/, "$1://10.0.2.2");
}

function useFile(row: Row): string | undefined {
  const url = typeof row.props.url === "string" ? row.props.url : "";
  const token = decodeFileToken(url);
  const resolved = useQuery(api.files.resolve, token === undefined ? "skip" : { token });
  if (token === undefined) return url === "" ? undefined : reachable(url);
  return typeof resolved === "string" ? reachable(resolved) : undefined;
}

function Media({ body, id, row }: { body: Body; id: BlockId; row: Row }) {
  const styles = sheets[useScheme()];
  if (row.type === "divider") return <View style={styles.divider} />;
  if (row.type === "image") return <Picture body={body} row={row} />;
  if (row.type === "table") return <Table table={row.table} edits={{ body, id }} />;
  return <FileCard row={row} />;
}

function aspectOf(width: unknown, height: unknown): number {
  const w = Number(width);
  const h = Number(height);
  return w > 0 && h > 0 ? w / h : 4 / 3;
}

function Picture({ body, row }: { body: Body; row: Row }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const uri = useFile(row);
  const aspect = aspectOf(row.props.width ?? row.props.previewWidth, row.props.height);
  const caption = typeof row.props.caption === "string" ? row.props.caption : "";
  return (
    <View style={styles.media}>
      <Pressable
        accessibilityLabel="Image"
        accessibilityRole="imagebutton"
        onPress={() => {
          if (uri !== undefined) body.viewing.write({ uri, aspect });
        }}
        style={[styles.picture, { aspectRatio: aspect }]}
      >
        {uri === undefined ? (
          <ActivityIndicator color={colors.content.tertiary} />
        ) : (
          <Image source={{ uri }} style={StyleSheet.absoluteFill} />
        )}
      </Pressable>
      {caption !== "" ? <Text style={styles.caption}>{caption}</Text> : null}
    </View>
  );
}

function FileCard({ row }: { row: Row }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const uri = useFile(row);
  const name =
    typeof row.props.name === "string" && row.props.name !== "" ? row.props.name : "File";
  return (
    <Pressable
      accessibilityRole="button"
      android_ripple={{ color: colors.background.hover }}
      disabled={uri === undefined}
      onPress={() => {
        if (uri !== undefined) void Linking.openURL(uri);
      }}
      style={({ pressed }) => [styles.file, ios && pressed && styles.pressed]}
    >
      <Symbol name={{ ios: "doc", android: "description" }} size={20} />
      <Text numberOfLines={1} style={styles.fileName}>
        {name}
      </Text>
      {uri === undefined ? <ActivityIndicator color={colors.content.tertiary} /> : null}
    </Pressable>
  );
}

/**
 * A table's cells in a grid that scrolls sideways; with `edits`, each cell of a keyed row an input
 * whose text is written when its editing ends.
 */
function Table({
  table,
  edits,
}: {
  table: Row["table"];
  edits?: { readonly body: Body; readonly id: BlockId };
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <ScrollView
      horizontal
      keyboardShouldPersistTaps="handled"
      showsHorizontalScrollIndicator={false}
      style={styles.table}
    >
      <View>
        {(table ?? []).map(({ _id, cells }, at) => (
          <View key={_id ?? at} style={styles.tableRow}>
            {cells.map((text, column) => {
              const style = [styles.cell, at === 0 && styles.headCell];
              if (edits === undefined || _id === undefined)
                return (
                  <Text key={column} style={style}>
                    {text}
                  </Text>
                );
              return (
                <TextInput
                  key={`${String(column)}:${text}`}
                  accessibilityLabel={`Row ${String(at + 1)}, column ${String(column + 1)}`}
                  defaultValue={text}
                  onEndEditing={({ nativeEvent }) =>
                    edits.body.cell(edits.id, _id, column, nativeEvent.text)
                  }
                  returnKeyType="done"
                  submitBehavior="blurAndSubmit"
                  {...caret(colors)}
                  style={style}
                  underlineColorAndroid="transparent"
                />
              );
            })}
          </View>
        ))}
      </View>
    </ScrollView>
  );
}

/**
 * A block as a savepoint kept it, to read: the editor's look with nothing to press or type. A file
 * or picture shows nothing, since a savepoint keeps its token, not what the device can show.
 */
export function Kept({
  block,
  number,
}: {
  block: Pick<Row, "type" | "props" | "content" | "table"> & { depth: number };
  number: number;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const { type, props, content, depth } = block;
  const indent = { paddingLeft: depth * INDENT };
  if (type === "divider") return <View style={[indent, styles.divider]} />;
  if (type === "table")
    return (
      <View style={indent}>
        <Table table={block.table} />
      </View>
    );
  if (solid.has(type)) return null;
  const words = (
    <Text style={[styles.input, kindStyle(styles, block)]}>{spans(colors, content, 0)}</Text>
  );
  const checked = props.checked === true;
  const marker =
    type === "bulletListItem" ? (
      <Text style={styles.bullet}>{["•", "◦", "▪"][depth % 3]}</Text>
    ) : type === "numberedListItem" ? (
      <Text style={styles.number}>{number}.</Text>
    ) : type === "checkListItem" ? (
      <View style={styles.marker}>
        <Symbol
          color={checked ? colors.content.primary : colors.content.secondary}
          name={
            checked
              ? { ios: "checkmark.circle.fill", android: "check_box" }
              : { ios: "circle", android: "check_box_outline_blank" }
          }
          size={22}
        />
      </View>
    ) : type === "toggleListItem" ? (
      <View style={[styles.marker, styles.open]}>
        <Symbol name={{ ios: "chevron.right", android: "chevron_right" }} size={14} />
      </View>
    ) : type === "callout" ? (
      <View style={styles.marker}>
        <Symbol
          color={colors.content.secondary}
          name={{ ios: "lightbulb", android: "lightbulb" }}
          size={18}
        />
      </View>
    ) : null;
  if (type === "quote")
    return (
      <View style={[indent, styles.quote]}>
        <View style={styles.stripes}>
          <View style={[styles.stripe, { backgroundColor: colors.line.emphasis }]} />
        </View>
        {words}
      </View>
    );
  if (type === "codeBlock") return <View style={[indent, styles.codeBox]}>{words}</View>;
  return (
    <View style={[indent, styles.line, type === "callout" && styles.callout]}>
      {marker}
      {words}
    </View>
  );
}

const UploadRow = memo(function UploadRow({ entry }: { entry: UploadEntry }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const { upload } = entry;
  const state = useSignal(upload.state);
  const aspect = aspectOf(upload.picked.width, upload.picked.height);
  return (
    <View style={[styles.row, { paddingLeft: entry.depth * INDENT + 24 }]}>
      <View style={styles.content}>
        <View style={[styles.picture, { aspectRatio: aspect }]}>
          <Image
            source={{ uri: upload.picked.uri }}
            style={[StyleSheet.absoluteFill, styles.storing]}
          />
          {state.kind === "unstored" ? (
            <View style={styles.badge}>
              <ActivityIndicator color={colors.content.primary} size="small" />
              <Text style={styles.badgeText}>Saving to this device</Text>
            </View>
          ) : (
            <Pressable
              accessibilityRole="button"
              onPress={() => void upload.place()}
              style={[styles.badge, styles.failed]}
            >
              <Text style={styles.badgeText}>
                {state.failure.kind === "said"
                  ? `Not saved: ${state.failure.message} Tap to retry.`
                  : "Not saved. Tap to retry."}
              </Text>
            </Pressable>
          )}
        </View>
      </View>
    </View>
  );
});

const SYMBOLS: Record<string, Glyph> = {
  text: { ios: "textformat", android: "text_fields" },
  h1: { ios: "textformat.size.larger", android: "format_h1" },
  h2: { ios: "textformat.size", android: "format_h2" },
  h3: { ios: "textformat.size.smaller", android: "format_h3" },
  bullet: { ios: "list.bullet", android: "format_list_bulleted" },
  number: { ios: "list.number", android: "format_list_numbered" },
  todo: { ios: "checklist", android: "checklist" },
  toggle: { ios: "chevron.right", android: "chevron_right" },
  quote: { ios: "text.quote", android: "format_quote" },
  code: { ios: "chevron.left.forwardslash.chevron.right", android: "code" },
  divider: { ios: "minus", android: "horizontal_rule" },
  callout: { ios: "lightbulb", android: "lightbulb" },
  image: { ios: "photo", android: "image" },
};

/**
 * The slash command's kinds as the keyboard bar's one row, as Swift's (`Bars.swift`): an icon and
 * label pill a kind, the first match tinted, the row fading at its trailing edge.
 */
function SlashChips({ body, query }: { body: Body; query: string }) {
  const styles = sheets[useScheme()];
  const colors = usePalette();
  return (
    <View style={styles.strip}>
      <ScrollView
        contentContainerStyle={styles.tools}
        horizontal
        keyboardShouldPersistTaps="always"
        showsHorizontalScrollIndicator={false}
      >
        {matching(query).map((kind, index) => (
          <Pressable
            accessibilityLabel={kind.label}
            accessibilityRole="button"
            accessibilityState={{ selected: index === 0 }}
            android_ripple={{ color: colors.background.hover }}
            key={kind.id}
            onPress={() => body.choose(kind)}
            style={({ pressed }) => [
              styles.pill,
              index === 0 && styles.pillOn,
              ios && pressed && styles.pressed,
            ]}
          >
            <Symbol
              color={colors.content.primary}
              name={SYMBOLS[kind.id] ?? { ios: "square", android: "check_box_outline_blank" }}
              size={15}
            />
            <Text style={styles.pillLabel}>{kind.label}</Text>
          </Pressable>
        ))}
      </ScrollView>
      <View pointerEvents="none" style={styles.fade}>
        {FADE.map((opacity) => (
          <View key={opacity} style={[styles.fadeStep, { opacity }]} />
        ))}
      </View>
    </View>
  );
}

/** The trailing fade's strips, clear to the bar's background. */
const FADE = [0.15, 0.35, 0.55, 0.75, 0.9, 1];

function KindMenu({ body }: { body: Body }) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const menu = useSignal(body.menu);
  if (menu === null || menu.mode === "slash") return null;
  const shown = matching("").filter((kind) => kind.type !== "image");
  if (shown.length === 0) return null;
  return (
    <ScrollView keyboardShouldPersistTaps="always" style={styles.menu}>
      {shown.map((kind) => (
        <Pressable
          accessibilityRole="menuitem"
          android_ripple={{ color: colors.background.hover }}
          key={kind.id}
          onPress={() => body.choose(kind)}
          style={({ pressed }) => [styles.menuItem, ios && pressed && styles.pressed]}
        >
          <View style={styles.menuIcon}>
            <Symbol
              name={SYMBOLS[kind.id] ?? { ios: "square", android: "check_box_outline_blank" }}
              size={16}
            />
          </View>
          <View style={styles.menuText}>
            <Text style={styles.menuLabel}>{kind.label}</Text>
            <Text style={styles.menuHint}>{kind.hint}</Text>
          </View>
        </Pressable>
      ))}
    </ScrollView>
  );
}

function Tool({
  label,
  symbol,
  onPress,
  active = false,
}: {
  label: string;
  symbol: Glyph;
  onPress: () => void;
  active?: boolean;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  return (
    <Pressable
      accessibilityLabel={label}
      accessibilityRole="button"
      android_ripple={{ color: colors.background.hover, borderless: true, radius: 20 }}
      hitSlop={4}
      onPress={onPress}
      style={({ pressed }) => [
        styles.tool,
        active && styles.toolActive,
        ios && pressed && styles.pressed,
      ]}
    >
      <Symbol
        color={active ? colors.content.primary : colors.content.secondary}
        name={symbol}
        size={18}
      />
    </Pressable>
  );
}

const MARKS: readonly { key: string; label: string; symbol: Glyph }[] = [
  { key: "bold", label: "Bold", symbol: { ios: "bold", android: "format_bold" } },
  { key: "italic", label: "Italic", symbol: { ios: "italic", android: "format_italic" } },
  {
    key: "underline",
    label: "Underline",
    symbol: { ios: "underline", android: "format_underlined" },
  },
  {
    key: "strike",
    label: "Strikethrough",
    symbol: { ios: "strikethrough", android: "format_strikethrough" },
  },
  {
    key: "code",
    label: "Code",
    symbol: { ios: "chevron.left.forwardslash.chevron.right", android: "code" },
  },
];

function MarkTools({ body, block, onLink }: { body: Body; block: Block; onLink: () => void }) {
  useSignal(block.view);
  return (
    <>
      {MARKS.map((mark) => (
        <Tool
          active={body.marked(block, mark.key, block.selection)}
          key={mark.key}
          label={mark.label}
          onPress={() => body.format(mark.key, true)}
          symbol={mark.symbol}
        />
      ))}
      <Tool
        active={body.marked(block, "link", block.selection)}
        label="Link"
        onPress={onLink}
        symbol={{ ios: "link", android: "link" }}
      />
    </>
  );
}

function Tools({ body, onLink }: { body: Body; onLink: () => void }) {
  const styles = sheets[useScheme()];
  const ranged = useSignal(body.range) !== null;
  const focused = useSignal(body.focused);
  const block = focused === null ? undefined : body.block(focused);
  const menu = useSignal(body.menu);
  if (menu?.mode === "slash" && matching(menu.query).length > 0)
    return (
      <View style={styles.bar}>
        <SlashChips body={body} query={menu.query} />
      </View>
    );
  return (
    <View style={styles.bar}>
      <KindMenu body={body} />
      <ScrollView
        contentContainerStyle={styles.tools}
        horizontal
        keyboardShouldPersistTaps="always"
        showsHorizontalScrollIndicator={false}
      >
        {ranged && block !== undefined ? (
          <MarkTools block={block} body={body} onLink={onLink} />
        ) : (
          <>
            <Tool
              label="Turn into"
              onPress={() => body.turning()}
              symbol={{ ios: "textformat", android: "text_fields" }}
            />
            <Tool
              label="Insert image"
              onPress={() => void body.pick()}
              symbol={{ ios: "photo", android: "image" }}
            />
            <Tool
              label="To-do"
              onPress={() => focused !== null && body.set(focused, "checkListItem", {})}
              symbol={{ ios: "checklist", android: "checklist" }}
            />
            <Tool
              label="Indent"
              onPress={() => block !== undefined && body.indent(block)}
              symbol={{ ios: "increase.indent", android: "format_indent_increase" }}
            />
            <Tool
              label="Outdent"
              onPress={() => block !== undefined && body.outdent(block)}
              symbol={{ ios: "decrease.indent", android: "format_indent_decrease" }}
            />
          </>
        )}
        <View style={styles.spacer} />
        <Tool
          label="Hide keyboard"
          onPress={() => Keyboard.dismiss()}
          symbol={{ ios: "keyboard.chevron.compact.down", android: "keyboard_hide" }}
        />
      </ScrollView>
    </View>
  );
}

function LinkPrompt({
  body,
  target,
  onClose,
}: {
  body: Body;
  target: Block | undefined;
  onClose: () => void;
}) {
  const colors = usePalette();
  const styles = sheets[useScheme()];
  const [url, setUrl] = useState("https://");
  const save = () => {
    if (target !== undefined && url.trim() !== "") body.format("link", url.trim(), target);
    onClose();
  };
  return (
    <Modal animationType="fade" onRequestClose={onClose} transparent visible={target !== undefined}>
      <View style={styles.scrim}>
        <View style={styles.dialog}>
          <Text style={styles.dialogTitle}>Link</Text>
          <TextInput
            autoCapitalize="none"
            autoCorrect={false}
            autoFocus
            keyboardType="url"
            onChangeText={setUrl}
            onSubmitEditing={save}
            placeholderTextColor={colors.content.secondary}
            {...caret(colors)}
            style={styles.dialogInput}
            value={url}
          />
          <View style={styles.dialogActions}>
            <Pressable accessibilityRole="button" onPress={onClose} style={styles.dialogButton}>
              <Text style={styles.dialogCancel}>Cancel</Text>
            </Pressable>
            <Pressable accessibilityRole="button" onPress={save} style={styles.dialogButton}>
              <Text style={styles.dialogSave}>Save</Text>
            </Pressable>
          </View>
        </View>
      </View>
    </Modal>
  );
}

function Toolbar({ body }: { body: Body }) {
  const focused = useSignal(body.focused);
  // The line under the title is no block, but its slash command shows the same bar.
  const slashing = useSignal(body.menu)?.mode === "slash";
  const [linking, setLinking] = useState<Block | undefined>(undefined);
  const [keyboard, setKeyboard] = useState(0);
  const insets = useSafeAreaInsets();
  useEffect(() => {
    const shown = Keyboard.addListener(ios ? "keyboardWillShow" : "keyboardDidShow", (event) => {
      Keyboard.scheduleLayoutAnimation(event);
      setKeyboard(event.endCoordinates.height);
    });
    const hidden = Keyboard.addListener(ios ? "keyboardWillHide" : "keyboardDidHide", (event) => {
      Keyboard.scheduleLayoutAnimation(event);
      setKeyboard(0);
    });
    return () => {
      shown.remove();
      hidden.remove();
    };
  }, []);
  const link = useCallback(() => setLinking(body.focusedBlock()), [body]);
  const prompt = <LinkPrompt body={body} onClose={() => setLinking(undefined)} target={linking} />;
  // Android's keyboard height leaves out the navigation bar under it.
  return (
    <>
      {(focused !== null || slashing) && keyboard > 0 ? <Tools body={body} onLink={link} /> : null}
      <View style={{ height: keyboard > 0 && !ios ? keyboard + insets.bottom : keyboard }} />
      {prompt}
    </>
  );
}

function SelectionBar({ body }: { body: Body }) {
  const styles = sheets[useScheme()];
  const selected = useSignal(body.selected);
  const insets = useSafeAreaInsets();
  if (selected.size === 0) return null;
  return (
    <View
      style={[styles.floating, styles.selectionBar, { paddingBottom: insets.bottom + space.sm }]}
    >
      <KindMenu body={body} />
      <View style={styles.tools}>
        <Text style={styles.count}>{selected.size} selected</Text>
        <View style={styles.spacer} />
        <Tool
          label="Turn into"
          onPress={() => body.turning()}
          symbol={{ ios: "textformat", android: "text_fields" }}
        />
        <Tool
          label="Copy"
          onPress={() => body.copy()}
          symbol={{ ios: "doc.on.doc", android: "content_copy" }}
        />
        <Tool
          label="Cut"
          onPress={() => {
            body.copy();
            body.remove();
          }}
          symbol={{ ios: "scissors", android: "content_cut" }}
        />
        <Tool
          label="Delete"
          onPress={() => body.remove()}
          symbol={{ ios: "trash", android: "delete" }}
        />
        <Tool
          label="Done"
          onPress={() => {
            body.menu.write(null);
            body.clear();
          }}
          symbol={{ ios: "xmark", android: "close" }}
        />
      </View>
    </View>
  );
}

function Viewer({ body }: { body: Body }) {
  const styles = sheets[useScheme()];
  const viewing = useSignal(body.viewing);
  const insets = useSafeAreaInsets();
  const close = () => body.viewing.write(null);
  return (
    <Modal
      animationType="fade"
      onRequestClose={close}
      statusBarTranslucent
      visible={viewing !== null}
    >
      <View style={styles.viewer}>
        {viewing !== null ? (
          <ScrollView
            centerContent
            contentContainerStyle={styles.viewerContent}
            maximumZoomScale={4}
            minimumZoomScale={1}
            showsHorizontalScrollIndicator={false}
            showsVerticalScrollIndicator={false}
          >
            <Image
              resizeMode="contain"
              source={{ uri: viewing.uri }}
              style={{ width: "100%", aspectRatio: viewing.aspect }}
            />
          </ScrollView>
        ) : null}
        <View style={[styles.viewerBar, { top: insets.top + space.sm }]}>
          <Tool label="Close" onPress={close} symbol={{ ios: "xmark", android: "close" }} />
          <Tool
            label="Share"
            onPress={() => {
              if (viewing !== null)
                void Share.share(ios ? { url: viewing.uri } : { message: viewing.uri });
            }}
            symbol={{ ios: "square.and.arrow.up", android: "share" }}
          />
        </View>
      </View>
    </Modal>
  );
}

function Footer({ body }: { body: Body }) {
  const styles = sheets[useScheme()];
  return (
    <Pressable
      accessibilityLabel="Add a block"
      onPress={() => body.append()}
      style={styles.footer}
    />
  );
}

export const BlockList = memo(function BlockList({
  body,
  header,
  wide,
}: {
  body: Body;
  header: ReactElement;
  wide: boolean;
}) {
  const styles = sheets[useScheme()];
  const listed = useSignal(body.list);
  const hidden = useSignal(body.lead.hides);
  const entries = useMemo(
    () => (hidden === undefined ? listed : listed.filter((entry) => entry.id !== hidden)),
    [listed, hidden],
  );
  const whole = useSyncExternalStore(body.phase.subscribe, () => {
    const phase = body.phase.get();
    return phase.kind === "shown" && phase.whole;
  });
  const held = useSyncExternalStore(body.drag.subscribe, () => body.drag.get().kind !== "none");
  const list = useRef<FlatList<Entry>>(null);
  useEffect(() => {
    body.reveal = (key) => {
      const index = entries.findIndex((entry) => entry.key === key);
      if (index >= 0) list.current?.scrollToIndex({ index, viewPosition: 0.4 });
    };
    return () => {
      body.reveal = undefined;
    };
  }, [body, entries]);
  const first = entries[0]?.id;
  const renderItem = useCallback<ListRenderItem<Entry>>(
    ({ item }) =>
      item.kind === "block" ? (
        <BlockRow body={body} entry={item} first={item.id === first} />
      ) : (
        <UploadRow entry={item} />
      ),
    [body, first],
  );
  return (
    <>
      <FlatList
        contentContainerStyle={[styles.list, wide && styles.wide]}
        contentInsetAdjustmentBehavior="automatic"
        data={entries}
        initialNumToRender={24}
        keyExtractor={keyOf}
        keyboardDismissMode="on-drag"
        keyboardShouldPersistTaps="handled"
        ListFooterComponent={whole ? <Footer body={body} /> : undefined}
        ListHeaderComponent={header}
        maxToRenderPerBatch={24}
        onScrollToIndexFailed={({ averageItemLength, index }) =>
          list.current?.scrollToOffset({ offset: averageItemLength * index })
        }
        ref={list}
        renderItem={renderItem}
        scrollEnabled={!held}
        style={styles.page}
      />
      <Toolbar body={body} />
      <SelectionBar body={body} />
      <Viewer body={body} />
    </>
  );
});

function keyOf(entry: Entry): string {
  return entry.key;
}

function sheet(colors: Palette) {
  return StyleSheet.create({
    page: {
      flex: 1,
      backgroundColor: colors.background.secondary,
    },
    list: {
      width: "100%",
      maxWidth: layout.column + 2 * space.xxxl,
      alignSelf: "center",
      paddingHorizontal: space.md,
      paddingTop: space.sm,
    },
    wide: {
      paddingHorizontal: space.xxxl,
    },
    row: {
      flexDirection: "row",
      alignItems: "flex-start",
      marginLeft: space.sm - GUTTER,
      borderRadius: radius.small,
    },
    selected: {
      backgroundColor: colors.background.selected,
    },
    lifted: {
      opacity: 0.4,
    },
    drop: {
      position: "absolute",
      right: 0,
      height: 3,
      borderRadius: 2,
      backgroundColor: colors.accent.base,
    },
    dropAbove: {
      top: -1,
      left: GUTTER,
    },
    dropBelow: {
      bottom: -1,
    },
    handle: {
      width: GUTTER,
      height: 34,
      alignItems: "center",
      justifyContent: "center",
    },
    hidden: {
      opacity: 0,
    },
    content: {
      flex: 1,
      minWidth: 0,
    },
    line: {
      flexDirection: "row",
      alignItems: "flex-start",
    },
    marker: {
      minWidth: 24,
      height: 34,
      alignItems: "center",
      justifyContent: "center",
      marginRight: 2,
    },
    open: {
      transform: [{ rotate: "90deg" }],
    },
    bullet: {
      minWidth: 24,
      color: colors.content.primary,
      fontSize: 20,
      lineHeight: 34,
      textAlign: "center",
      marginRight: 2,
    },
    number: {
      minWidth: 24,
      color: colors.content.primary,
      fontSize: prose,
      lineHeight: 34,
      textAlign: "right",
      marginRight: 6,
      fontVariant: ["tabular-nums"],
    },
    input: {
      flex: 1,
      color: colors.content.primary,
      fontSize: prose,
      lineHeight: ios ? 25 : 24,
      paddingHorizontal: 0,
      paddingVertical: ios ? 4.5 : 5,
      textAlignVertical: "top",
    },
    h1: {
      ...heading.h1,
      paddingTop: space.md,
    },
    h2: {
      ...heading.h2,
      paddingTop: space.sm,
    },
    h3: {
      ...heading.h3,
      paddingTop: space.xs,
    },
    code: {
      fontFamily: mono,
      fontSize: 14,
      lineHeight: 20,
    },
    codeBox: {
      backgroundColor: colors.background.primary,
      borderRadius: radius.small,
      borderCurve: "continuous",
      paddingHorizontal: space.md,
      paddingVertical: space.xs,
      marginVertical: space.xs,
    },
    checked: {
      color: colors.content.tertiary,
      textDecorationLine: "line-through",
    },
    quote: {
      flexDirection: "row",
      gap: space.md,
      marginVertical: 2,
    },
    stripes: {
      width: 3,
    },
    stripe: {
      flex: 1,
    },
    callout: {
      backgroundColor: colors.background.tertiary,
      borderRadius: radius.small,
      borderCurve: "continuous",
      paddingHorizontal: space.sm,
      paddingVertical: space.xs,
      marginVertical: space.xs,
    },
    divider: {
      height: StyleSheet.hairlineWidth * 2,
      backgroundColor: colors.line.standard,
      marginVertical: 16,
    },
    media: {
      paddingVertical: space.xs,
      gap: space.xs,
    },
    picture: {
      width: "100%",
      overflow: "hidden",
      alignItems: "center",
      justifyContent: "center",
      borderRadius: radius.small,
      borderCurve: "continuous",
      backgroundColor: colors.background.primary,
    },
    caption: {
      color: colors.content.secondary,
      fontSize: small,
    },
    storing: {
      opacity: 0.55,
    },
    badge: {
      position: "absolute",
      left: space.sm,
      bottom: space.sm,
      right: space.sm,
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
      borderRadius: radius.small,
      backgroundColor: "rgba(0, 0, 0, 0.6)",
      paddingHorizontal: space.md,
      paddingVertical: space.sm,
    },
    failed: {
      backgroundColor: colors.background.error,
    },
    badgeText: {
      flexShrink: 1,
      color: colors.content.primary,
      fontSize: small,
    },
    file: {
      flexDirection: "row",
      alignItems: "center",
      gap: space.md,
      overflow: "hidden",
      borderWidth: 1,
      borderColor: colors.line.standard,
      borderRadius: radius.small,
      borderCurve: "continuous",
      backgroundColor: colors.background.primary,
      padding: space.md,
      marginVertical: space.xs,
    },
    fileName: {
      flex: 1,
      color: colors.content.primary,
      fontSize: text.subhead.fontSize,
    },
    table: {
      marginVertical: space.xs,
    },
    tableRow: {
      flexDirection: "row",
    },
    cell: {
      minWidth: 96,
      borderWidth: StyleSheet.hairlineWidth,
      borderColor: colors.line.standard,
      color: colors.content.primary,
      fontSize: text.subhead.fontSize,
      padding: space.sm,
    },
    headCell: {
      fontWeight: "600",
      backgroundColor: colors.background.primary,
    },
    pressed: {
      opacity: 0.6,
    },
    bar: {
      borderTopWidth: StyleSheet.hairlineWidth,
      borderTopColor: colors.line.standard,
      backgroundColor: colors.background.primary,
    },
    floating: {
      position: "absolute",
      left: 0,
      right: 0,
      bottom: 0,
      backgroundColor: colors.background.primary,
    },
    selectionBar: {
      borderTopWidth: StyleSheet.hairlineWidth,
      borderTopColor: colors.line.standard,
    },
    tools: {
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm,
      paddingHorizontal: space.md,
      paddingVertical: space.sm,
      flexGrow: 1,
    },
    tool: {
      width: PILL + space.sm,
      height: PILL,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: PILL / 2,
      borderWidth: StyleSheet.hairlineWidth,
      borderColor: colors.line.standard,
      backgroundColor: colors.background.secondary,
    },
    toolActive: {
      backgroundColor: colors.background.selected,
    },
    strip: {
      flexDirection: "row",
    },
    pill: {
      height: PILL,
      flexDirection: "row",
      alignItems: "center",
      gap: space.sm - 2,
      paddingLeft: space.md,
      paddingRight: space.lg - 2,
      borderRadius: PILL / 2,
      borderWidth: StyleSheet.hairlineWidth,
      borderColor: colors.line.standard,
      backgroundColor: colors.background.secondary,
    },
    // Swift's tinted pill: the accent at about a fifth, in either scheme.
    pillOn: {
      backgroundColor: `${colors.accent.base}2e`,
      borderColor: "transparent",
    },
    pillLabel: {
      color: colors.content.primary,
      fontSize: 15,
      fontWeight: "500",
    },
    fade: {
      position: "absolute",
      top: 0,
      bottom: 0,
      right: 0,
      width: space.xxxl,
      flexDirection: "row",
    },
    fadeStep: {
      flex: 1,
      backgroundColor: colors.background.primary,
    },
    spacer: {
      flex: 1,
    },
    count: {
      color: colors.content.secondary,
      fontSize: small,
      paddingHorizontal: space.sm,
    },
    menu: {
      maxHeight: 248,
      borderBottomWidth: StyleSheet.hairlineWidth,
      borderBottomColor: colors.line.standard,
    },
    menuItem: {
      flexDirection: "row",
      alignItems: "center",
      gap: space.md,
      paddingHorizontal: space.lg,
      paddingVertical: 10,
    },
    menuIcon: {
      width: 30,
      height: 30,
      alignItems: "center",
      justifyContent: "center",
      borderRadius: radius.small,
      borderWidth: StyleSheet.hairlineWidth,
      borderColor: colors.line.standard,
      backgroundColor: colors.background.secondary,
    },
    menuText: {
      flex: 1,
      gap: 1,
    },
    menuLabel: {
      color: colors.content.primary,
      fontSize: text.subhead.fontSize,
    },
    menuHint: {
      color: colors.content.tertiary,
      fontSize: small,
    },
    scrim: {
      flex: 1,
      alignItems: "center",
      justifyContent: "center",
      backgroundColor: "rgba(0, 0, 0, 0.5)",
      padding: space.xxl,
    },
    dialog: {
      width: "100%",
      maxWidth: 360,
      gap: space.md,
      borderRadius: ios ? 14 : 28,
      borderCurve: "continuous",
      backgroundColor: colors.background.tertiary,
      padding: space.xl,
    },
    dialogTitle: {
      color: colors.content.primary,
      fontSize: text.title.fontSize,
      fontWeight: "600",
    },
    dialogInput: {
      color: colors.content.primary,
      fontSize: text.subhead.fontSize,
      borderRadius: radius.small,
      backgroundColor: colors.background.primary,
      paddingHorizontal: space.md,
      paddingVertical: space.sm,
    },
    dialogActions: {
      flexDirection: "row",
      justifyContent: "flex-end",
      gap: space.sm,
    },
    dialogButton: {
      paddingHorizontal: space.md,
      paddingVertical: space.sm,
    },
    dialogCancel: {
      color: colors.content.secondary,
      fontSize: text.subhead.fontSize,
    },
    dialogSave: {
      color: colors.content.primary,
      fontSize: text.subhead.fontSize,
      fontWeight: "600",
    },
    viewer: {
      flex: 1,
      backgroundColor: "#000000",
    },
    viewerContent: {
      flexGrow: 1,
      justifyContent: "center",
    },
    viewerBar: {
      position: "absolute",
      left: space.lg,
      right: space.lg,
      flexDirection: "row",
      justifyContent: "space-between",
    },
    footer: {
      height: 160,
    },
  });
}

const sheets = { light: sheet(palettes.light), dark: sheet(palettes.dark) };
type Sheet = ReturnType<typeof sheet>;
