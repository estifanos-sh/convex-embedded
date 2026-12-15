import type { PasteEvent, KeyEvent, ScrollBoxRenderable } from "@opentui/core";
import { useKeyboard, usePaste } from "@opentui/react";
import { useQuery } from "convex/react";
import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useSyncExternalStore,
  type ReactNode,
} from "react";

import { api } from "../../convex/_generated/api.ts";
import type { Id } from "../../convex/_generated/dataModel.ts";
import type { Entry } from "../../lib/editor.ts";
import { detail } from "../../lib/failure.ts";
import { matching, solid } from "../../lib/kinds.ts";
import { title as titled, unsealed, type Space } from "../../lib/workspace.ts";
import type { Block } from "./lib/block.ts";
import { Body } from "./lib/body.ts";
import { client } from "./lib/client.ts";
import { BOLD, Boundary, DIM, failures, INVERSE, Quiet, said, tone, useSignal } from "./ui.tsx";

/**
 * The open page: its title, then its blocks in outline order, held by the shared editor model
 * ({@link Body}) as the web and React Native editors hold them, so a structural write shows its
 * blocks as it is made and the device runs every keystroke offline over rows it holds.
 */
export function Note(props: {
  space: Space;
  page: Id<"pages">;
  active: boolean;
  onLeave: () => void;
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
}): ReactNode {
  const { space, page, active, onLeave } = props;
  const editable = space.member.role !== "viewer";
  const body = useMemo(
    () => new Body(client, space.space._id, page, failures),
    [space.space._id, page],
  );
  useEffect(() => {
    body.open();
    return () => body.close();
  }, [body]);
  const got = useQuery(api.pages.get, { id: page });
  const heading = got?.page === undefined ? undefined : titled(got.page);
  useEffect(() => {
    if (heading !== undefined) body.titled(heading);
  }, [body, heading]);
  const entries = useSignal(body.entries);
  const loaded = useSignal(body.loaded);
  const refused = useSignal(body.refused);
  const save = useSignal(body.save);
  const menu = useSignal(body.menu);
  const caret = useSignal(body.caret);
  const scroll = useRef<ScrollBoxRenderable>(null);
  const line = caret.kind === "title" ? "title" : caret.key;
  useEffect(() => {
    if (active) scroll.current?.scrollChildIntoView(`line-${line}`);
  }, [active, line]);

  const keys = (key: KeyEvent): void => {
    if (!active) return;
    if (key.name === "escape") {
      if (body.menu.get() !== null) return body.dismiss();
      return onLeave();
    }
    if (got === undefined || got === null || unsealed(got.page.title) === undefined) return;
    // Keys arrive faster than renders: each reads the caret as the last key left it.
    const spot = body.caret.get();
    const block = spot.kind === "block" ? body.keyed(spot.key) : undefined;
    if (spot.kind === "block" && block === undefined) return;
    const text = block === undefined ? body.title.draft : block.text;
    const offset = Math.min(spot.at, text.length);
    const name = key.name;
    const open = body.menu.get();
    const slash = open?.mode === "slash" && open.id === block?.id ? open : undefined;
    if (slash !== undefined && (name === "up" || name === "down"))
      return body.step(name === "up" ? -1 : 1, matching(slash.query).length);
    if (name === "up") {
      if (block === undefined) return;
      const above = body.previous(block.id);
      if (above === undefined) return body.lift(Math.min(offset, body.title.draft.length));
      return body.place(above, at(Math.min(offset, above.text.length)));
    }
    if (name === "down") {
      const below = block === undefined ? first(body, entries) : body.following(block.id);
      if (below !== undefined) body.place(below, at(Math.min(offset, below.text.length)));
      return;
    }
    if (name === "left" && !key.ctrl) {
      if (offset > 0) return move(body, block, before(text, offset));
      if (block === undefined) return;
      const above = body.previous(block.id);
      if (above === undefined) return body.lift(body.title.draft.length);
      return body.place(above, at(above.text.length));
    }
    if (name === "right" && !key.ctrl) {
      if (offset < text.length) return move(body, block, after(text, offset));
      const below = block === undefined ? first(body, entries) : body.following(block.id);
      if (below !== undefined) body.place(below, at(0));
      return;
    }
    if (name === "home" || (key.ctrl && name === "a")) return move(body, block, 0);
    if (name === "end" || (key.ctrl && name === "e")) return move(body, block, text.length);
    if (!editable) return;
    if (name === "return") {
      if (block === undefined) return body.descend(offset);
      return body.enter(block, at(offset));
    }
    if (block === undefined) {
      if (key.ctrl || key.meta || name === "tab") return;
      return edit(body, undefined, text, keyed(key, text, offset));
    }
    if (name === "tab") return key.shift ? body.outdent(block) : body.indent(block);
    if (key.ctrl && name === "t") {
      if (block.row.type === "checkListItem") body.check(block.id);
      return;
    }
    if (name === "backspace" && offset === 0) {
      if (block.row.type === "paragraph" && body.previous(block.id) === undefined)
        return body.rise(block);
      return body.backspace(block);
    }
    if (name === "delete" && offset === text.length) return body.join(block);
    if (key.ctrl || key.meta) return;
    edit(body, block, text, keyed(key, text, offset));
  };
  useKeyboard(keys);

  const paste = useCallback(
    (event: PasteEvent) => {
      if (!active || !editable) return;
      const pasted = new TextDecoder().decode(event.bytes).replace(/\s*\n\s*/g, " ");
      const spot = body.caret.get();
      const block = spot.kind === "block" ? body.keyed(spot.key) : undefined;
      if (spot.kind === "block" && block === undefined) return;
      const text = block === undefined ? body.title.draft : block.text;
      const offset = Math.min(spot.at, text.length);
      edit(body, block, text, {
        text: text.slice(0, offset) + pasted + text.slice(offset),
        at: offset + pasted.length,
      });
    },
    [active, editable, body],
  );
  usePaste(paste);

  if (got === undefined) return <Quiet> …</Quiet>;
  if (got === null) return <Quiet> This page is gone.</Quiet>;
  // docs/spec/fields/sealed.yaml, Delivered
  if (unsealed(got.page.title) === undefined)
    return <Quiet> Sealed · Locked. It opens once a device that opens it adds this one.</Quiet>;
  return (
    <scrollbox ref={scroll} flexGrow={1} paddingLeft={2} paddingRight={2} paddingTop={1}>
      <TitleLine body={body} caret={active && caret.kind === "title" ? caret.at : null} />
      <box height={1} />
      {refused !== undefined ? (
        <text fg={tone.refused}>{said(refused)}</text>
      ) : !loaded ? (
        <Quiet>…</Quiet>
      ) : entries.length === 0 ? (
        <Quiet>{editable && active ? "⏎ to start writing" : ""}</Quiet>
      ) : (
        entries.map((entry, index) => {
          const block = body.block(entry.id);
          if (block === undefined) return null;
          const here = active && caret.kind === "block" && caret.key === entry.key;
          return (
            <BlockLine
              key={entry.key}
              first={index === 0}
              block={block}
              entry={entry}
              caret={here ? caret.at : null}
              query={here && menu?.mode === "slash" && menu.id === entry.id ? menu : undefined}
            />
          );
        })
      )}
      {save.kind === "failed" ? <text fg={tone.refused}>{detail(save.failure)}</text> : null}
    </scrollbox>
  );
}

function TitleLine(props: { body: Body; caret: number | null }): ReactNode {
  const { title } = props.body;
  const subscribe = useCallback((listener: () => void) => title.subscribe(listener), [title]);
  const draft = useSyncExternalStore(subscribe, () => title.draft);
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

/**
 * One block's line. It takes the block and its entry, each the same object while unchanged, so
 * only the line typed in, or the one the caret left or reached, renders.
 */
const BlockLine = memo(function BlockLine(props: {
  block: Block;
  entry: Entry;
  first: boolean;
  caret: number | null;
  query: { readonly query: string; readonly index: number } | undefined;
}): ReactNode {
  const { block, entry, query } = props;
  const { row, rich } = useSignal(block.look);
  const look = shape(row.type, row.props, entry.number);
  return (
    <box id={`line-${entry.key}`} flexDirection="column">
      <box
        flexDirection="row"
        paddingLeft={entry.depth * 2}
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
          <Caretted text={rich.text} at={props.caret} attributes={look.attributes} fg={look.fg} />
        )}
      </box>
      {query === undefined ? null : <Kinds query={query.query} index={query.index} />}
    </box>
  );
});

/** The slash menu under its block: the kinds its query matches, the one ⏎ picks inverse. */
function Kinds(props: { query: string; index: number }): ReactNode {
  const found = matching(props.query);
  if (found.length === 0) return <Quiet> No kind matches</Quiet>;
  return (
    <box flexDirection="column" paddingLeft={2}>
      {found.map((kind, at) => (
        <text key={kind.id} attributes={at === props.index ? INVERSE : 0}>
          {kind.label}
          <span fg={tone.muted}> {kind.hint}</span>
        </text>
      ))}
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

/** A collapsed caret at `offset`. */
function at(offset: number): { start: number; end: number } {
  return { start: offset, end: offset };
}

/** The first block that shows text, where the caret goes down from the title. */
function first(body: Body, entries: readonly Entry[]): Block | undefined {
  for (const entry of entries) {
    const block = body.block(entry.id);
    if (block !== undefined && !solid.has(block.row.type)) return block;
  }
  return undefined;
}

/** The caret at `offset` of the title, or of `block`. */
function move(body: Body, block: Block | undefined, offset: number): void {
  if (block === undefined) body.lift(offset);
  else body.place(block, at(offset));
}

/** What a key makes of `text` with the caret at `offset`, when it edits it. */
function keyed(
  key: KeyEvent,
  text: string,
  offset: number,
): { text: string; at: number } | undefined {
  if (key.name === "backspace") {
    if (offset === 0) return undefined;
    const from = before(text, offset);
    return { text: text.slice(0, from) + text.slice(offset), at: from };
  }
  if (key.name === "delete") {
    if (offset === text.length) return undefined;
    return { text: text.slice(0, offset) + text.slice(after(text, offset)), at: offset };
  }
  if (key.ctrl || key.meta) return undefined;
  const typed = key.sequence;
  if (typed.length === 0 || typed < " " || typed === "\x7f") return undefined;
  return { text: text.slice(0, offset) + typed + text.slice(offset), at: offset + typed.length };
}

/** A keystroke: the title or `block` now shows `next`, the caret after it. */
function edit(
  body: Body,
  block: Block | undefined,
  text: string,
  next: { text: string; at: number } | undefined,
): void {
  if (next === undefined || next.text === text) return;
  if (block === undefined) return body.retitle(next.text, next.at);
  body.place(block, at(next.at));
  block.type(next.text);
  body.typed(block, next.text, at(next.at));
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
