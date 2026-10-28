import { memo, useSyncExternalStore, type KeyboardEvent, type ReactElement } from "react";
import { ChevronRight, GripVertical, Lightbulb } from "lucide-react";

import type { Id } from "~convex/_generated/dataModel";

import type { Block } from "../lib/block";
import { blocksType, type Body } from "../lib/body";
import { useSignal } from "../lib/signal";
import { useEditor } from "./context";
import styles from "./editor.module.css";
import { matching, solid } from "./kinds";
import { FileView, ImageView, TableView } from "./media";
import { caretOf, rangeAt, replace, textOf, type Caret } from "./text";

/** The drag of a block by its handle, under this type. */
export const dragType = "application/x-convex-embedded-notes-block";

const placeholders: Record<string, string> = {
  heading: "Heading",
  bulletListItem: "List",
  numberedListItem: "List",
  checkListItem: "To-do",
  toggleListItem: "Toggle",
  quote: "Quote",
  codeBlock: "Code",
  callout: "Callout",
};

/** Whether the caret's line is the input's first (`up`) or last: where an arrow leaves it. */
function edge(element: HTMLElement, caret: Caret, up: boolean): boolean {
  const length = textOf(element).length;
  if (length === 0) return true;
  const at = up ? caret.start : caret.end;
  const rect = rangeAt(element, at).getBoundingClientRect();
  if (rect.height === 0) return up ? at === 0 : at === length;
  const bound = rangeAt(element, up ? 0 : length).getBoundingClientRect();
  if (bound.height === 0) return up ? at === 0 : at === length;
  return up ? rect.top - bound.top < rect.height / 2 : bound.bottom - rect.bottom < rect.height / 2;
}

/** Moves the block selection out of the inputs: the list takes the keys while blocks are selected. */
function leave(list: HTMLElement | null): void {
  document.getSelection()?.removeAllRanges();
  list?.focus({ preventScroll: true });
}

function onKey(
  event: KeyboardEvent<HTMLDivElement>,
  body: Body,
  block: Block,
  editor: ReturnType<typeof useEditor>,
): void {
  const element = event.currentTarget;
  if (event.nativeEvent.isComposing) return;
  if (
    !event.metaKey &&
    !event.ctrlKey &&
    !event.altKey &&
    body.hold({ key: event.key, shift: event.shiftKey })
  ) {
    event.preventDefault();
    return;
  }
  const caret = caretOf(element) ?? { start: 0, end: 0 };
  const collapsed = caret.start === caret.end;
  const mod = event.metaKey || event.ctrlKey;
  const slash = body.slash.get();
  if (slash?.id === block.id) {
    const kinds = matching(slash.query);
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      body.pick(event.key === "ArrowDown" ? 1 : -1, kinds.length);
      return;
    }
    if (event.key === "Enter" || event.key === "Tab") {
      const kind = kinds[slash.index];
      if (kind !== undefined) {
        event.preventDefault();
        editor.choose(kind);
        return;
      }
    }
    if (event.key === "Escape") {
      event.preventDefault();
      body.dismiss();
      return;
    }
  }
  if (mod && !event.altKey) {
    const key = event.key.toLowerCase();
    const mark =
      key === "b"
        ? "bold"
        : key === "i"
          ? "italic"
          : key === "u"
            ? "underline"
            : key === "e"
              ? "code"
              : event.shiftKey && (key === "x" || key === "s")
                ? "strike"
                : undefined;
    if (mark !== undefined) {
      event.preventDefault();
      body.mark(block, caret, mark);
      return;
    }
    if (key === "k" && !collapsed) {
      event.preventDefault();
      body.linking.write(true);
      return;
    }
  }
  switch (event.key) {
    case "Enter": {
      event.preventDefault();
      if (event.shiftKey || (block.row.type === "codeBlock" && !mod)) {
        replace(element, caret, "\n");
        body.typed(block, caretOf(element) ?? caret);
        return;
      }
      body.enter(block, caret);
      return;
    }
    case "Backspace":
      if (collapsed && caret.start === 0 && !mod) {
        event.preventDefault();
        body.backspace(block);
      }
      return;
    case "Delete":
      if (collapsed && caret.end === textOf(element).length) {
        event.preventDefault();
        body.join(block);
      }
      return;
    case "Tab":
      event.preventDefault();
      if (event.shiftKey) body.outdent(block, caret);
      else body.indent(block, caret);
      return;
    case "Escape":
      event.preventDefault();
      body.select(block.id);
      leave(editor.list.current);
      return;
    case "ArrowUp":
    case "ArrowDown": {
      const up = event.key === "ArrowUp";
      if (!edge(element, caret, up)) return;
      if (event.shiftKey) {
        event.preventDefault();
        body.select(block.id);
        body.extend(up ? -1 : 1);
        leave(editor.list.current);
        return;
      }
      const next = up ? body.previous(block.id) : body.following(block.id);
      if (next === undefined) return;
      event.preventDefault();
      const at = up ? next.text.length : 0;
      body.focus(next.id, { start: at, end: at });
      return;
    }
    case "ArrowLeft":
      if (collapsed && caret.start === 0 && !event.shiftKey) {
        const next = body.previous(block.id);
        if (next === undefined) return;
        event.preventDefault();
        body.focus(next.id, { start: next.text.length, end: next.text.length });
      }
      return;
    case "ArrowRight":
      if (collapsed && caret.end === textOf(element).length && !event.shiftKey) {
        const next = body.following(block.id);
        if (next === undefined) return;
        event.preventDefault();
        body.focus(next.id, { start: 0, end: 0 });
      }
      return;
  }
}

/** A block of text: its native input showing its marks, written a keystroke at a time. */
function TextInput(props: { block: Block; type: string; level: number }): ReactElement {
  const editor = useEditor();
  const { body } = editor;
  const { block } = props;
  const className = [
    styles.input,
    props.type === "heading" ? styles[`h${String(Math.min(Math.max(props.level, 1), 3))}`] : "",
    props.type === "codeBlock" ? styles.codeBlock : "",
  ].join(" ");
  return (
    <div
      ref={block.attach}
      className={className}
      contentEditable="plaintext-only"
      role="textbox"
      aria-multiline="true"
      aria-label={placeholders[props.type] ?? "Text"}
      data-placeholder={placeholders[props.type] ?? "Type '/' for commands"}
      spellCheck={props.type !== "codeBlock"}
      onInput={(event) => {
        body.typed(block, caretOf(event.currentTarget) ?? { start: 0, end: 0 });
      }}
      onKeyDown={(event) => onKey(event, body, block, editor)}
      onCompositionStart={() => block.compose(true)}
      onCompositionEnd={() => block.compose(false)}
      onPaste={(event) => {
        const data = event.clipboardData;
        const files = [...data.files];
        if (files.length > 0) {
          event.preventDefault();
          void body.upload(files, block.id);
          return;
        }
        const blocks = data.getData(blocksType);
        const text = data.getData("text/plain");
        if (blocks === "" && (props.type === "codeBlock" || !text.includes("\n"))) {
          event.preventDefault();
          const element = event.currentTarget;
          replace(element, caretOf(element) ?? { start: 0, end: 0 }, text);
          body.typed(block, caretOf(element) ?? { start: 0, end: 0 });
          return;
        }
        event.preventDefault();
        body.paste(block.id, blocks, text);
      }}
      onClick={(event) => {
        if (!(event.metaKey || event.ctrlKey) || !(event.target instanceof Element)) return;
        const link = event.target.closest("a");
        if (link !== null) window.open(link.href, "_blank", "noreferrer");
      }}
    />
  );
}

/** A block's marker before its text: bullet, number, checkbox, toggle or callout icon. */
function Marker(props: {
  id: Id<"blocks">;
  type: string;
  number: number;
  checked: boolean;
  collapsed: boolean;
}): ReactElement | null {
  const { body } = useEditor();
  switch (props.type) {
    case "bulletListItem":
      return <span className={styles.bullet} aria-hidden="true" />;
    case "numberedListItem":
      return <span className={styles.number}>{props.number}.</span>;
    case "checkListItem":
      return (
        <input
          className={styles.check}
          type="checkbox"
          checked={props.checked}
          aria-label={props.checked ? "Mark not done" : "Mark done"}
          onChange={() => body.check(props.id)}
        />
      );
    case "toggleListItem":
      return (
        <button
          className={styles.chevron}
          type="button"
          aria-expanded={!props.collapsed}
          aria-label={props.collapsed ? "Show what is inside" : "Hide what is inside"}
          data-open={!props.collapsed}
          onMouseDown={(event) => event.preventDefault()}
          onClick={() => body.toggle(props.id)}
        >
          <ChevronRight size={16} />
        </button>
      );
    case "callout":
      return (
        <span className={styles.calloutIcon} aria-hidden="true">
          <Lightbulb size={17} />
        </span>
      );
    default:
      return null;
  }
}

/**
 * One block in the list: its drag handle, its marker and its input, or what a block without text
 * holds (a divider, an image, a file, a table). It renders when its type, props or place change;
 * a keystroke lays the text into its input without rendering it.
 */
export const BlockView = memo(function BlockView(props: {
  id: Id<"blocks">;
  depth: number;
  number: number;
  collapsed: boolean;
  drop: "before" | "after" | undefined;
}): ReactElement | null {
  const editor = useEditor();
  const { body } = editor;
  const block = body.block(props.id);
  if (block === undefined) return null;
  return <Present {...props} block={block} />;
});

function Present(props: {
  block: Block;
  depth: number;
  number: number;
  collapsed: boolean;
  drop: "before" | "after" | undefined;
}): ReactElement {
  const editor = useEditor();
  const { body } = editor;
  const { block } = props;
  const look = useSignal(block.look);
  const selected = useSyncExternalStore(
    body.selected.subscribe,
    () => body.selected.get().has(block.id),
    () => false,
  );
  const level = typeof look.props.level === "number" ? look.props.level : 1;
  const checked = look.props.checked === true;
  const content = !solid.has(look.type) ? (
    <>
      <Marker
        id={block.id}
        type={look.type}
        number={props.number}
        checked={checked}
        collapsed={props.collapsed}
      />
      <TextInput block={block} type={look.type} level={level} />
    </>
  ) : look.type === "divider" ? (
    <hr className={styles.divider} />
  ) : look.type === "image" ? (
    <ImageView props={look.props} />
  ) : look.type === "table" || look.table !== undefined ? (
    <TableView table={look.table} />
  ) : (
    <FileView props={look.props} />
  );
  return (
    <div
      className={styles.row}
      data-block={block.id}
      data-type={look.type}
      data-checked={checked}
      data-selected={selected}
      data-drop={props.drop}
      style={{ paddingInlineStart: `${String(props.depth * 26)}px` }}
    >
      <button
        className={styles.handle}
        type="button"
        draggable
        aria-label="Drag to move, click to select"
        onMouseDown={(event) => event.preventDefault()}
        onClick={(event) => {
          body.select(block.id, event.shiftKey);
          leave(editor.list.current);
        }}
        onDragStart={(event) => {
          event.dataTransfer.setData(dragType, block.id);
          event.dataTransfer.effectAllowed = "move";
          const row = event.currentTarget.parentElement;
          if (row !== null) event.dataTransfer.setDragImage(row, 0, 12);
        }}
      >
        <GripVertical size={15} />
      </button>
      <div className={styles.body} data-level={level}>
        {content}
      </div>
    </div>
  );
}
