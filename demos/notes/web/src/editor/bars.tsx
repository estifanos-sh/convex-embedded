import { useEffect, useMemo, useRef, useState, type ReactElement } from "react";
import { Menu } from "@base-ui/react/menu";
import { Popover } from "@base-ui/react/popover";
import { Toolbar } from "@base-ui/react/toolbar";

import type { icons as meanings } from "../../../lib/icons";
import { Icon } from "../icon";
import type { Block } from "../lib/block";
import type { Body } from "../lib/body";
import { useSignal } from "../../../lib/hooks";
import { useEditor } from "./context";
import styles from "./editor.module.css";
import { kinds, matching } from "../../../lib/kinds";
import { caretOf, rangeAt, type Caret } from "./text";

const icons: Record<string, keyof typeof meanings> = {
  text: "text",
  h1: "heading1",
  h2: "heading2",
  h3: "heading3",
  bullet: "bulleted",
  number: "numbered",
  todo: "todo",
  toggle: "toggle",
  quote: "quote",
  code: "code",
  divider: "divider",
  callout: "callout",
  image: "image",
};

/** A rectangle the popup is placed against: where a caret or a selection is drawn. */
function anchor(rect: () => DOMRect) {
  return { getBoundingClientRect: rect };
}

/** The slash menu: the kinds of block matching what follows the `/`, the pick moved by the arrows. */
export function SlashMenu(): ReactElement | null {
  const editor = useEditor();
  const { body } = editor;
  const menu = useSignal(body.menu);
  const slash = menu?.mode === "slash" ? menu : undefined;
  const element = slash === undefined ? null : (body.block(slash.id)?.element ?? null);
  // One anchor while the slash stays put: a new one makes the popover measure and place itself again.
  const at = useMemo(
    () =>
      slash === undefined || element === null
        ? undefined
        : anchor(() => rangeAt(element, slash.start).getBoundingClientRect()),
    [element, slash],
  );
  if (slash === undefined || element === null || at === undefined) return null;
  const found = matching(slash.query);
  return (
    <Popover.Root open onOpenChange={(open) => !open && body.dismiss()} modal={false}>
      <Popover.Portal>
        <Popover.Positioner
          className={styles.positioner}
          anchor={at}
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
                        <Icon name={icons[kind.id] ?? "text"} size={18} />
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

const marks: { key: string; label: string; icon: keyof typeof meanings }[] = [
  { key: "bold", label: "Bold", icon: "bold" },
  { key: "italic", label: "Italic", icon: "italic" },
  { key: "underline", label: "Underline", icon: "underline" },
  { key: "strike", label: "Strikethrough", icon: "strike" },
  { key: "code", label: "Code", icon: "code" },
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
  const element = held?.block.element ?? null;
  const at = useMemo(
    () =>
      held === undefined || element === null
        ? undefined
        : anchor(() => rangeAt(element, held.caret.start, held.caret.end).getBoundingClientRect()),
    [element, held],
  );
  if (held === undefined || element === null || at === undefined) return null;
  const { block, caret } = held;
  const close = (): void => {
    body.linking.write(false);
    setAddress("");
    block.focus(caret);
  };
  return (
    <Popover.Root open modal={false} onOpenChange={(open) => !open && body.linking.write(false)}>
      <Popover.Portal>
        <Popover.Positioner className={styles.positioner} anchor={at} side="top" sideOffset={8}>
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
                {marks.map(({ key, label, icon }) => (
                  <Toolbar.Button
                    key={key}
                    className={styles.barButton}
                    aria-label={label}
                    aria-pressed={body.marked(block, key, caret)}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => body.mark(block, caret, key)}
                  >
                    <Icon name={icon} size={16} />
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
                  <Icon name="link" size={16} />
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
          <Icon name="turn" size={16} />
          Turn into
        </Menu.Trigger>
        <Menu.Portal>
          <Menu.Positioner className={styles.positioner} sideOffset={6} align="start">
            <Menu.Popup className={styles.menu} finalFocus={list} data-editor-popup="">
              {kinds
                .filter((kind) => kind.type !== "divider" && kind.type !== "image")
                .map((kind) => {
                  return (
                    <Menu.Item
                      key={kind.id}
                      className={styles.menuItem}
                      onClick={() => body.turn(kind.type, kind.props)}
                    >
                      <span className={styles.menuIcon}>
                        <Icon name={icons[kind.id] ?? "text"} size={16} />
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
        <Icon name="copy" size={16} />
      </button>
      <button
        className={styles.barButton}
        type="button"
        aria-label="Delete"
        onClick={() => body.remove()}
      >
        <Icon name="trash" size={16} />
      </button>
    </div>
  );
}
