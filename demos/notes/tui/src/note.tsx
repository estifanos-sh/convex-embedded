import type { PasteEvent, KeyEvent, ScrollBoxRenderable } from "@opentui/core";
import { useKeyboard, usePaste } from "@opentui/react";
import { usePaginatedQuery, useQuery } from "convex/react";
import type { FunctionReturnType } from "convex/server";
import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useSyncExternalStore,
  type ReactNode,
} from "react";

import { api } from "../../convex/_generated/api.ts";
import type { Id } from "../../convex/_generated/dataModel.ts";
import { shortcuts, solid } from "../../lib/kinds.ts";
import type { Title } from "../../lib/title.ts";
import { title as titled, type Space } from "../../lib/workspace.ts";
import { client } from "./lib/client.ts";
import { Editor, type BlockRow } from "./lib/editor.ts";
import { BOLD, Boundary, DIM, INVERSE, Quiet, said, tone } from "./ui.tsx";

type OrderRow = FunctionReturnType<typeof api.pages.outline>[number];

/** One line of the page as the screen lays it out: the block, how deep it sits, its list number. */
type Line = { readonly row: BlockRow; readonly depth: number; readonly number: number };

/** How many blocks one page of `pages:blocks` loads. */
const PAGE = 128;

/**
 * The open page: its title, then its blocks in outline order. The page, its outline and its blocks
 * are held as the web editor holds them, so the device runs every keystroke offline over rows it
 * holds; each line re-renders alone when its row changes.
 */
export function Note(props: {
  space: Space;
  page: Id<"pages">;
  active: boolean;
  onLeave: () => void;
  report: (error: unknown) => void;
}): ReactNode {
  return (
    <Boundary
      key={props.page}
      fallback={(error) => (
        <box padding={1}>
          <text fg={tone.refused}>{said(error)}</text>
        </box>
      )}
    >
      <Page {...props} />
    </Boundary>
  );
}

function Page(props: {
  space: Space;
  page: Id<"pages">;
  active: boolean;
  onLeave: () => void;
  report: (error: unknown) => void;
}): ReactNode {
  const { space, page, active, onLeave, report } = props;
  const sealed = space.space.kind === "private";
  const editable = space.member.role !== "viewer";
  const editor = useMemo(
    () => new Editor(client, space.space._id, page, sealed),
    [space.space._id, page, sealed],
  );
  const got = useQuery(api.pages.get, { id: page });
  const outline = useQuery(api.pages.outline, { id: page });
  const blocks = usePaginatedQuery(api.pages.blocks, { id: page }, { initialNumItems: PAGE });
  const { status, loadMore } = blocks;
  useEffect(() => {
    if (status === "CanLoadMore") loadMore(PAGE);
  }, [status, loadMore]);
  const lines = useMemo(() => laid(outline ?? [], blocks.results), [outline, blocks.results]);
  const caret = useSyncExternalStore(editor.caret.subscribe, editor.caret.get);
  const present = caret.kind === "title" || lines.some((line) => line.row._id === caret.id);
  // A block this device inserted is read under its hosted id once its insert settles
  // (docs/spec/storage/ids.md, Settled): `pages:block` answers that id, and the caret follows.
  const followed = useQuery(
    api.pages.block,
    caret.kind === "block" && !present ? { id: caret.id } : "skip",
  );
  useEffect(() => {
    const now = editor.caret.get();
    if (followed === undefined || followed === null || now.kind !== "block") return;
    if (followed !== now.id) editor.caret.write({ ...now, id: followed });
  }, [editor, followed]);

  const scroll = useRef<ScrollBoxRenderable>(null);
  const key = caret.kind === "title" ? "title" : caret.id;
  useEffect(() => {
    if (active) scroll.current?.scrollChildIntoView(`line-${key}`);
  }, [active, key]);

  const draft = (index: number): string =>
    index < 0
      ? editor.title(got?.page === undefined ? "" : titled(got.page)).draft
      : editor.block(lineAt(lines, index).row).draft;
  const place = (index: number, offset: number): void => {
    if (index < 0) editor.caret.write({ kind: "title", at: offset });
    else editor.caret.write({ kind: "block", id: lineAt(lines, index).row._id, at: offset });
  };
  const run = (write: Promise<unknown>): void => {
    write.catch(report);
  };

  const edit = (at: number, text: string, next: number, typed: string): void => {
    run(editor.type(text, next));
    if (at < 0 || typed === "") return;
    const { row } = lineAt(lines, at);
    if (row.type !== "paragraph") return;
    for (const [strip, kind] of shortcuts)
      if (text.startsWith(strip) && next === strip.length)
        return run(editor.convert(row, kind.type, kind.props, strip));
  };

  const keys = (key: KeyEvent): void => {
    if (!active || got === undefined || got === null) return;
    // Keys arrive faster than renders: each reads the caret as the last key left it.
    const caret = editor.caret.get();
    const at = caret.kind === "title" ? -1 : lines.findIndex((line) => line.row._id === caret.id);
    if (caret.kind === "block" && at < 0) return;
    const text = draft(at);
    const offset = Math.min(caret.at, text.length);
    const name = key.name;
    if (name === "escape") return onLeave();
    if (name === "up")
      return at >= 0 ? place(at - 1, Math.min(offset, draft(at - 1).length)) : undefined;
    if (name === "down") {
      if (at + 1 >= lines.length) return;
      return place(at + 1, Math.min(offset, draft(at + 1).length));
    }
    if (name === "left" && !key.ctrl) {
      if (offset > 0) return place(at, before(text, offset));
      if (at >= 0) place(at - 1, draft(at - 1).length);
      return;
    }
    if (name === "right" && !key.ctrl) {
      if (offset < text.length) return place(at, after(text, offset));
      if (at + 1 < lines.length) place(at + 1, 0);
      return;
    }
    if (name === "home" || (key.ctrl && name === "a")) return place(at, 0);
    if (name === "end" || (key.ctrl && name === "e")) return place(at, text.length);
    if (!editable) return;
    if (name === "return") {
      if (at < 0) return run(editor.insert(null));
      return run(editor.split(lineAt(lines, at).row, offset));
    }
    if (name === "tab" && at >= 0) {
      const { row } = lineAt(lines, at);
      return run(key.shift ? editor.outdent(row) : editor.indent(row));
    }
    if (key.ctrl && name === "t" && at >= 0) {
      const { row } = lineAt(lines, at);
      if (row.type === "checkListItem") run(editor.check(row));
      return;
    }
    if (name === "backspace") {
      if (offset > 0) {
        const from = before(text, offset);
        return edit(at, text.slice(0, from) + text.slice(offset), from, "");
      }
      if (at < 0) return;
      const { row } = lineAt(lines, at);
      if (row.type !== "paragraph") return run(editor.turn(row, "paragraph", {}));
      if (at === 0) {
        if (text === "" && lines.length > 1) run(editor.remove(row));
        return place(-1, draft(-1).length);
      }
      const above = lineAt(lines, at - 1).row;
      if (solid.has(above.type)) return run(editor.remove(above));
      return run(editor.merge(row, above));
    }
    if (name === "delete") {
      if (offset < text.length)
        return edit(at, text.slice(0, offset) + text.slice(after(text, offset)), offset, "");
      if (at < 0 || at + 1 >= lines.length) return;
      return run(editor.merge(lineAt(lines, at + 1).row, lineAt(lines, at).row));
    }
    if (key.ctrl || key.meta) return;
    const typed = key.sequence;
    if (typed.length === 0 || typed < " " || typed === "\x7f") return;
    edit(at, text.slice(0, offset) + typed + text.slice(offset), offset + typed.length, typed);
  };
  useKeyboard(keys);

  const paste = useCallback(
    (event: PasteEvent) => {
      if (!active || !editable) return;
      const pasted = new TextDecoder().decode(event.bytes).replace(/\s*\n\s*/g, " ");
      const caret = editor.caret.get();
      const key =
        caret.kind === "title" ? -1 : lines.findIndex((line) => line.row._id === caret.id);
      if (caret.kind === "block" && key < 0) return;
      const text = key < 0 ? editor.title("").draft : editor.block(lineAt(lines, key).row).draft;
      const offset = Math.min(caret.at, text.length);
      editor
        .type(text.slice(0, offset) + pasted + text.slice(offset), offset + pasted.length)
        .catch(report);
    },
    [active, editable, editor, lines, report],
  );
  usePaste(paste);

  if (got === undefined) return <Quiet> …</Quiet>;
  if (got === null) return <Quiet> This page is gone.</Quiet>;
  return (
    <scrollbox ref={scroll} flexGrow={1} paddingLeft={2} paddingRight={2} paddingTop={1}>
      <TitleLine
        editor={editor}
        text={titled(got.page)}
        caret={active && caret.kind === "title" ? caret.at : null}
      />
      <box height={1} />
      {lines.length === 0 ? (
        <Quiet>{editable && active ? "⏎ to start writing" : ""}</Quiet>
      ) : (
        lines.map((line, index) => (
          <BlockLine
            key={line.row._id}
            first={index === 0}
            editor={editor}
            line={line}
            caret={active && caret.kind === "block" && caret.id === line.row._id ? caret.at : null}
          />
        ))
      )}
    </scrollbox>
  );
}

function TitleLine(props: { editor: Editor; text: string; caret: number | null }): ReactNode {
  const { editor, text } = props;
  const line = useMemo(() => editor.title(text), [editor]);
  useEffect(() => editor.read("title", text), [editor, text]);
  const draft = useDraft(line);
  return (
    <box id="line-title">
      {props.caret === null && draft === "" ? (
        <text fg={tone.muted} attributes={BOLD}>
          Untitled
        </text>
      ) : (
        <Caretted text={draft} at={props.caret} attributes={BOLD} />
      )}
    </box>
  );
}

function BlockLine(props: {
  editor: Editor;
  line: Line;
  first: boolean;
  caret: number | null;
}): ReactNode {
  const { editor, line } = props;
  const { row, depth, number } = line;
  const text = (row.sealed ?? row).content.text;
  const writer = useMemo(() => editor.block(row), [editor, row._id]);
  useEffect(() => editor.read(row._id, text, row), [editor, row, text]);
  const draft = useDraft(writer);
  const props_ = (row.sealed ?? row).props;
  const look = shape(row.type, props_, number);
  return (
    <box
      id={`line-${row._id}`}
      flexDirection="row"
      paddingLeft={depth * 2}
      marginTop={row.type === "heading" && !props.first ? 1 : 0}
    >
      {look.marker === "" ? null : (
        <text fg={look.markerTone} flexShrink={0}>
          {look.marker}
        </text>
      )}
      {row.type === "divider" ? (
        <text fg={tone.faint}>{"─".repeat(40)}</text>
      ) : (
        <Caretted text={draft} at={props.caret} attributes={look.attributes} fg={look.fg} />
      )}
    </box>
  );
}

/** How a block of `type` reads in a terminal: a marker before its text, and its text's style. */
function shape(
  type: string,
  props: Record<string, unknown>,
  number: number,
): { marker: string; markerTone: string; attributes: number; fg: string | undefined } {
  const plain = { marker: "", markerTone: tone.muted, attributes: 0, fg: undefined };
  switch (type) {
    case "heading":
      return { ...plain, attributes: BOLD, fg: props.level === 1 ? tone.accent : undefined };
    case "bulletListItem":
      return { ...plain, marker: "• " };
    case "numberedListItem":
      return { ...plain, marker: `${number}. ` };
    case "checkListItem":
      return props.checked === true
        ? { ...plain, marker: "[x] ", markerTone: tone.live, attributes: DIM }
        : { ...plain, marker: "[ ] " };
    case "toggleListItem":
      return { ...plain, marker: "▸ " };
    case "quote":
      return { ...plain, marker: "│ ", markerTone: tone.faint, fg: tone.muted };
    case "codeBlock":
      return { ...plain, marker: "  ", fg: tone.away };
    default:
      return plain;
  }
}

/** `text` with the caret at `at` drawn as an inverse cell, or plain when the caret is elsewhere. */
function Caretted(props: {
  text: string;
  at: number | null;
  attributes?: number;
  fg?: string | undefined;
}): ReactNode {
  const { text, at, attributes = 0, fg } = props;
  if (at === null)
    return (
      <text wrapMode="word" attributes={attributes} {...(fg === undefined ? {} : { fg })}>
        {text === "" ? " " : text}
      </text>
    );
  const from = Math.min(at, text.length);
  const to = from < text.length ? after(text, from) : from;
  return (
    <text wrapMode="char" attributes={attributes} {...(fg === undefined ? {} : { fg })}>
      {text.slice(0, from)}
      <span attributes={attributes | INVERSE}>
        {from < text.length ? text.slice(from, to) : " "}
      </span>
      {text.slice(to)}
    </text>
  );
}

/** The text a line's writer shows, re-rendering only that line when it changes. */
function useDraft(line: Title): string {
  const subscribe = useCallback((listener: () => void) => line.subscribe(listener), [line]);
  return useSyncExternalStore(subscribe, () => line.draft);
}

/** The page's blocks in outline order, each with its depth and its number in a numbered list. */
function laid(outline: readonly OrderRow[], rows: readonly BlockRow[]): Line[] {
  const byId = new Map(rows.map((row) => [row._id, row]));
  const children = new Map<string, readonly Id<"blocks">[]>();
  let top: readonly Id<"blocks">[] = [];
  for (const order of outline)
    if (order.parent === undefined) top = order.blocks;
    else children.set(order.parent, order.blocks);
  const out: Line[] = [];
  const seen = new Set<string>();
  const walk = (ids: readonly Id<"blocks">[], depth: number): void => {
    let number = 0;
    for (const id of ids) {
      const row = byId.get(id);
      if (row === undefined || seen.has(id)) continue;
      seen.add(id);
      number = row.type === "numberedListItem" ? number + 1 : 0;
      out.push({ row, depth, number });
      walk(children.get(id) ?? [], depth + 1);
    }
  };
  walk(top, 0);
  return out;
}

function lineAt(lines: readonly Line[], index: number): Line {
  const line = lines[index];
  if (line !== undefined) return line;
  const last = lines[lines.length - 1];
  if (last !== undefined) return last;
  throw new RangeError(`no line ${index}`);
}

/** The offset one code point before `at`. */
function before(text: string, at: number): number {
  const low = text.charCodeAt(at - 1);
  return at >= 2 && low >= 0xdc00 && low <= 0xdfff ? at - 2 : at - 1;
}

/** The offset one code point after `at`. */
function after(text: string, at: number): number {
  const high = text.charCodeAt(at);
  return high >= 0xd800 && high <= 0xdbff ? at + 2 : at + 1;
}
