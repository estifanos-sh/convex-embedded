import { useEffect, useRef, useState, type ReactElement } from "react";
import { Menu } from "@base-ui/react/menu";
import { Popover } from "@base-ui/react/popover";
import { Toolbar } from "@base-ui/react/toolbar";
import {
  Bold,
  CheckSquare,
  ChevronRight,
  Code,
  Copy,
  Heading1,
  Heading2,
  Heading3,
  ImageIcon,
  Italic,
  Lightbulb,
  Link,
  List,
  ListOrdered,
  Minus,
  Pilcrow,
  Quote,
  Repeat2,
  SquareCode,
  Strikethrough,
  Trash2,
  Underline,
  type LucideIcon,
} from "lucide-react";

import type { Block } from "../lib/block";
import type { Body } from "../lib/body";
import { useSignal } from "../lib/signal";
import { useEditor } from "./context";
import styles from "./editor.module.css";
import { kinds, matching } from "../../../lib/kinds";
import { caretOf, rangeAt, type Caret } from "./text";

const icons: Record<string, LucideIcon> = {
  text: Pilcrow,
  h1: Heading1,
  h2: Heading2,
  h3: Heading3,
  bullet: List,
  number: ListOrdered,
  todo: CheckSquare,
  toggle: ChevronRight,
  quote: Quote,
  code: SquareCode,
  divider: Minus,
  callout: Lightbulb,
  image: ImageIcon,
};

/** A rectangle the popup is placed against: where a caret or a selection is drawn. */
function anchor(rect: () => DOMRect) {
  return { getBoundingClientRect: rect };
}

/** The slash menu: the kinds of block matching what follows the `/`, the pick moved by the arrows. */
export function SlashMenu(): ReactElement | null {
  const editor = useEditor();
  const { body } = editor;
  const slash = useSignal(body.slash);
  if (slash === undefined) return null;
  const element = body.block(slash.id)?.element;
  if (element == null) return null;
  const found = matching(slash.query);
  return (
    <Popover.Root open onOpenChange={(open) => !open && body.dismiss()} modal={false}>
      <Popover.Portal>
        <Popover.Positioner
          className={styles.positioner}
          anchor={anchor(() => rangeAt(element, slash.start).getBoundingClientRect())}
          side="bottom"
          align="start"
          sideOffset={6}
        >
          <Popover.Popup
            className={styles.menu}
            initialFocus={false}
            finalFocus={false}
            data-editor-popup=""
          >
            <div role="listbox" aria-label="Turn into">
              {found.length === 0 ? (
                <div className={styles.menuEmpty}>No matching blocks</div>
              ) : (
                found.map((kind, at) => {
                  const Icon = icons[kind.id] ?? Pilcrow;
                  return (
                    <button
                      key={kind.id}
                      className={styles.menuItem}
                      type="button"
                      role="option"
                      aria-selected={at === slash.index}
                      ref={(item) => {
                        if (at === slash.index) item?.scrollIntoView({ block: "nearest" });
                      }}
                      onMouseDown={(event) => event.preventDefault()}
                      onClick={() => editor.choose(kind)}
                    >
                      <span className={styles.menuIcon}>
                        <Icon size={17} />
                      </span>
                      <span className={styles.menuCopy}>
                        <strong>{kind.label}</strong>
                        <small>{kind.hint}</small>
                      </span>
                    </button>
                  );
                })
              )}
            </div>
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}

type Selected = { block: Block; caret: Caret };

const marks: { key: string; label: string; icon: LucideIcon }[] = [
  { key: "bold", label: "Bold", icon: Bold },
  { key: "italic", label: "Italic", icon: Italic },
  { key: "underline", label: "Underline", icon: Underline },
  { key: "strike", label: "Strikethrough", icon: Strikethrough },
  { key: "code", label: "Code", icon: Code },
];

/** The text selected inside one block's input, when there is some. */
function selectedText(body: Body, list: HTMLElement | null): Selected | undefined {
  const selection = document.getSelection();
  if (list === null || selection === null || selection.rangeCount === 0 || selection.isCollapsed)
    return undefined;
  const node = selection.anchorNode;
  const row = (node instanceof Element ? node : node?.parentElement)?.closest("[data-block]");
  if (row === null || row === undefined || !list.contains(row)) return undefined;
  const input = row.querySelector<HTMLElement>("[contenteditable]");
  if (input === null) return undefined;
  const caret = caretOf(input);
  if (caret === undefined || caret.start === caret.end) return undefined;
  const block = body.decode(row.getAttribute("data-block") ?? "");
  return block === undefined ? undefined : { block, caret };
}

/** The formatting bar over a selection inside a block: its marks, and a link. */
export function FormatBar(): ReactElement | null {
  const editor = useEditor();
  const { body } = editor;
  const linking = useSignal(body.linking);
  const [held, setHeld] = useState<Selected | undefined>(undefined);
  const [address, setAddress] = useState("");
  const linkRef = useRef<HTMLInputElement | null>(null);
  useEffect(() => {
    const read = (): void => {
      const next = selectedText(body, editor.list.current);
      if (next === undefined && body.linking.get()) return;
      setHeld((current) =>
        current?.block === next?.block &&
        current?.caret.start === next?.caret.start &&
        current?.caret.end === next?.caret.end
          ? current
          : next,
      );
    };
    document.addEventListener("selectionchange", read);
    return () => document.removeEventListener("selectionchange", read);
  }, [body, editor.list]);
  useEffect(() => {
    if (linking) linkRef.current?.focus();
  }, [linking]);
  if (held === undefined) return null;
  const { block, caret } = held;
  const element = block.element;
  if (element === null) return null;
  const close = (): void => {
    body.linking.write(false);
    setAddress("");
    block.focus(caret);
  };
  return (
    <Popover.Root open modal={false} onOpenChange={(open) => !open && body.linking.write(false)}>
      <Popover.Portal>
        <Popover.Positioner
          className={styles.positioner}
          anchor={anchor(() => rangeAt(element, caret.start, caret.end).getBoundingClientRect())}
          side="top"
          sideOffset={8}
        >
          <Popover.Popup
            className={styles.bar}
            initialFocus={false}
            finalFocus={false}
            data-editor-popup=""
          >
            {linking ? (
              <form
                className={styles.linkForm}
                onSubmit={(event) => {
                  event.preventDefault();
                  const url = address.trim();
                  if (url !== "") body.mark(block, caret, "link", url);
                  close();
                }}
              >
                <input
                  ref={linkRef}
                  className={styles.linkInput}
                  type="url"
                  placeholder="Paste a link"
                  aria-label="Link address"
                  value={address}
                  onChange={(event) => setAddress(event.currentTarget.value)}
                  onKeyDown={(event) => {
                    if (event.key === "Escape") {
                      event.preventDefault();
                      close();
                    }
                  }}
                />
              </form>
            ) : (
              <Toolbar.Root className={styles.toolbar} aria-label="Format">
                {marks.map(({ key, label, icon: Icon }) => (
                  <Toolbar.Button
                    key={key}
                    className={styles.barButton}
                    aria-label={label}
                    aria-pressed={body.marked(block, key, caret)}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => body.mark(block, caret, key)}
                  >
                    <Icon size={15} />
                  </Toolbar.Button>
                ))}
                <Toolbar.Separator className={styles.barSeparator} />
                <Toolbar.Button
                  className={styles.barButton}
                  aria-label="Link"
                  aria-pressed={body.marked(block, "link", caret)}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => {
                    if (body.marked(block, "link", caret)) body.mark(block, caret, "link", null);
                    else body.linking.write(true);
                  }}
                >
                  <Link size={15} />
                </Toolbar.Button>
              </Toolbar.Root>
            )}
          </Popover.Popup>
        </Popover.Positioner>
      </Popover.Portal>
    </Popover.Root>
  );
}

/** What the selected blocks can be turned into, copied as, or deleted. */
export function SelectionBar(): ReactElement | null {
  const { body, list } = useEditor();
  const selected = useSignal(body.selected);
  if (selected.size === 0) return null;
  return (
    <div className={styles.selection} role="toolbar" aria-label="Selected blocks">
      <span className={styles.selectionCount}>
        {selected.size} {selected.size === 1 ? "block" : "blocks"}
      </span>
      <Menu.Root>
        <Menu.Trigger className={styles.barButton} aria-label="Turn into">
          <Repeat2 size={15} />
          Turn into
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Positioner className={styles.positioner} sideOffset={6} align="start">
            <Menu.Popup className={styles.menu} finalFocus={list} data-editor-popup="">
              {kinds
                .filter((kind) => kind.type !== "divider" && kind.type !== "image")
                .map((kind) => {
                  const Icon = icons[kind.id] ?? Pilcrow;
                  return (
                    <Menu.Item
                      key={kind.id}
                      className={styles.menuItem}
                      onClick={() => body.turn(kind.type, kind.props)}
                    >
                      <span className={styles.menuIcon}>
                        <Icon size={16} />
                      </span>
                      <span className={styles.menuCopy}>
                        <strong>{kind.label}</strong>
                      </span>
                    </Menu.Item>
                  );
                })}
            </Menu.Popup>
          </Menu.Positioner>
        </Menu.Portal>
      </Menu.Root>
      <button
        className={styles.barButton}
        type="button"
        aria-label="Copy"
        onClick={() => {
          const { text } = body.copy();
          void navigator.clipboard.writeText(text);
        }}
      >
        <Copy size={15} />
      </button>
      <button
        className={styles.barButton}
        type="button"
        aria-label="Delete"
        onClick={() => body.remove()}
      >
        <Trash2 size={15} />
      </button>
    </div>
  );
}
