import {
  forwardRef,
  memo,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
  type DragEvent,
  type ReactElement,
} from "react";

import type { Id } from "~convex/_generated/dataModel";

import { BlockView, dragType } from "./editor/block-view";
import { FormatBar, SelectionBar, SlashMenu } from "./editor/bars";
import { EditorContext, type Editor } from "./editor/context";
import styles from "./editor/editor.module.css";
import type { Kind } from "../../lib/kinds";
import { UploadView } from "./editor/media";
import { caretOf } from "./editor/text";
import { Body, blocksType, type EditorStatus, type Stroke, type UploadNotice } from "./lib/body";
import { client } from "./lib/client";
import { PlainBlocks } from "./lib/plain";
import { SealedBlocks } from "./lib/sealed";
import type { Signal } from "../../lib/signal";
import { useSignal } from "./lib/signal";
import type { Upload } from "./lib/upload";
import { Details } from "./ui";

export interface EditorPaneHandle {
  close: () => Promise<void>;
  flush: () => Promise<void>;
  focus: () => void;
  /** Takes a key pressed outside the body while the body is placing the caret. */
  hold: (stroke: Stroke) => boolean;
  selectFile: () => void;
}

interface EditorPaneProps {
  space: Id<"spaces">;
  /** A private space's blocks are sealed: the editor writes each value whole ({@link SealedBlocks}). */
  sealed: boolean;
  documentId: Id<"pages">;
  empty: ReactElement;
  reopenNonce: number;
  /** Where the open body's save state is shown, outside the editor. */
  status: Signal<EditorStatus | null>;
  onUpload: (notice: UploadNotice) => void;
  reportError: (message: string) => void;
}

type Drop = { id: Id<"blocks">; side: "before" | "after" };

/** The row under a pointer or a drag: the block id it shows, and which half the point is in. */
function rowAt(
  target: EventTarget | null,
  y: number,
): { id: string; side: Drop["side"] } | undefined {
  if (!(target instanceof Element)) return undefined;
  const row = target.closest("[data-block]");
  const id = row?.getAttribute("data-block");
  if (row == null || id == null) return undefined;
  const rect = row.getBoundingClientRect();
  return { id, side: y < rect.top + rect.height / 2 ? "before" : "after" };
}

/** A block, and the files being stored after it. */
function Placed(props: {
  uploads: readonly Upload[] | undefined;
  children: ReactElement;
}): ReactElement {
  if (props.uploads === undefined) return props.children;
  return (
    <>
      {props.children}
      {props.uploads.map((upload) => (
        <UploadView key={upload.token} upload={upload} />
      ))}
    </>
  );
}

/**
 * The open document's body: a list of blocks, each its own native input, and the slash menu,
 * formatting bar and selection bar over it. Reads come from the body's watches; every edit is an
 * intent the body sends.
 */
const EditorPane = memo(
  forwardRef<EditorPaneHandle, EditorPaneProps>(function EditorPane(props, ref): ReactElement {
    const { space, sealed, documentId, onUpload, reportError, reopenNonce, status } = props;
    const [retry, setRetry] = useState(0);
    // A restored revision and a retry each open the body afresh.
    const body = useMemo(
      () =>
        new Body(
          client,
          sealed
            ? new SealedBlocks(client, space, documentId)
            : new PlainBlocks(client, space, documentId),
          documentId,
          onUpload,
        ),
      [space, sealed, documentId, onUpload, reopenNonce, retry],
    );
    const listRef = useRef<HTMLDivElement | null>(null);
    const fileRef = useRef<HTMLInputElement | null>(null);
    const pickAfter = useRef<Id<"blocks"> | null>(null);
    const pressed = useRef<Id<"blocks"> | undefined>(undefined);
    const [drop, setDrop] = useState<Drop | undefined>(undefined);

    useEffect(() => {
      body.open();
      return () => {
        void body
          .close()
          .catch((error: unknown) =>
            reportError(error instanceof Error ? error.message : String(error)),
          );
      };
    }, [body, reportError]);

    useEffect(() => {
      const push = (): void => status.write(body.status.get());
      push();
      const stop = body.status.subscribe(push);
      return () => {
        stop();
        status.write(null);
      };
    }, [body, status]);

    useEffect(() => {
      const flush = (): void => void body.flush().catch(() => undefined);
      window.addEventListener("pagehide", flush);
      return () => window.removeEventListener("pagehide", flush);
    }, [body]);

    useEffect(() => {
      const track = (): void => {
        const active = document.activeElement;
        if (!(active instanceof HTMLElement) || !listRef.current?.contains(active)) return;
        if (!active.isContentEditable) return;
        const block = body.decode(active.closest("[data-block]")?.getAttribute("data-block") ?? "");
        const caret = caretOf(active);
        if (block !== undefined && caret !== undefined) body.caret({ id: block.id, caret });
      };
      const away = (event: PointerEvent): void => {
        if (event.target instanceof Node && listRef.current?.contains(event.target)) {
          if (event.target instanceof Element && event.target.closest("[contenteditable]")) {
            body.release();
            body.caret(undefined);
          }
          return;
        }
        if (event.target instanceof Element && event.target.closest("[data-editor-popup]")) return;
        body.caret(undefined);
        body.clear();
      };
      document.addEventListener("selectionchange", track);
      document.addEventListener("pointerdown", away);
      return () => {
        document.removeEventListener("selectionchange", track);
        document.removeEventListener("pointerdown", away);
      };
    }, [body]);

    const loaded = useSignal(body.loaded);
    const entries = useSignal(body.entries);
    const uploads = useSignal(body.uploads);
    // The error alone: every keystroke flips `saving`, and a render of the pane walks every block.
    const failure = useSyncExternalStore(body.status.subscribe, () => {
      const status = body.status.get();
      return status.kind === "failed" ? status.error : null;
    });

    useLayoutEffect(() => body.rendered(), [body, entries]);

    const editor = useMemo<Editor>(() => {
      const pick = (after: Id<"blocks"> | null): void => {
        pickAfter.current = after;
        fileRef.current?.click();
      };
      return {
        body,
        list: listRef,
        pick,
        choose: (kind: Kind) => {
          if (kind.type !== "image") return body.choose(kind);
          pick(body.unslash()?.id ?? null);
        },
      };
    }, [body]);

    useImperativeHandle(
      ref,
      () => ({
        close: () => body.close(),
        flush: () => body.flush(),
        focus: () => {
          const first = body.entries.get()[0];
          const block = first === undefined ? undefined : body.block(first.id);
          if (block === undefined || block.element === null) body.append();
          else body.focus(block.id, { start: 0, end: 0 });
        },
        hold: (stroke: Stroke) => body.hold(stroke),
        selectFile: () => editor.pick(body.entries.get().at(-1)?.id ?? null),
      }),
      [body, editor],
    );

    if (!loaded) {
      if (failure === null) return props.empty;
      return (
        <div className="editorLoadError" role="alert">
          <strong>This document could not be opened.</strong>
          <Details code={failure.code} />
          <button className="textButton" type="button" onClick={() => setRetry((at) => at + 1)}>
            Retry opening
          </button>
        </div>
      );
    }

    const placed = new Map<string, Upload[]>();
    for (const upload of uploads) {
      const key = upload.after ?? "";
      placed.set(key, [...(placed.get(key) ?? []), upload]);
    }
    const shown = new Set<string>(entries.map((entry) => entry.id));
    const loose = uploads.filter((upload) => upload.after !== null && !shown.has(upload.after));

    const onDragOver = (event: DragEvent<HTMLDivElement>): void => {
      const moving = event.dataTransfer.types.includes(dragType);
      if (!moving && !event.dataTransfer.types.includes("Files")) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = moving ? "move" : "copy";
      const at = rowAt(event.target, event.clientY);
      const block = at === undefined ? undefined : body.decode(at.id);
      const next =
        block === undefined || at === undefined ? undefined : { id: block.id, side: at.side };
      setDrop((current) =>
        current?.id === next?.id && current?.side === next?.side ? current : next,
      );
    };

    const onDrop = (event: DragEvent<HTMLDivElement>): void => {
      const target = drop;
      setDrop(undefined);
      const moving = event.dataTransfer.getData(dragType);
      const files = [...event.dataTransfer.files];
      if (moving === "" && files.length === 0) return;
      event.preventDefault();
      if (moving !== "") {
        const block = body.decode(moving);
        if (block !== undefined && target !== undefined)
          body.move(block.id, target.id, target.side);
        return;
      }
      const index =
        target === undefined ? -1 : entries.findIndex((entry) => entry.id === target.id);
      const after =
        target === undefined
          ? (entries.at(-1)?.id ?? null)
          : target.side === "after"
            ? target.id
            : (entries[index - 1]?.id ?? null);
      void body.upload(files, after);
    };

    return (
      <EditorContext.Provider value={editor}>
        <input
          ref={fileRef}
          className="sr-only"
          type="file"
          multiple
          accept="image/*,application/pdf,text/plain"
          tabIndex={-1}
          onChange={(event) => {
            const files = [...(event.currentTarget.files ?? [])];
            event.currentTarget.value = "";
            if (files.length > 0) void body.upload(files, pickAfter.current);
          }}
        />
        <div
          ref={listRef}
          className={styles.editor}
          tabIndex={-1}
          aria-label="Document body"
          onPointerDown={(event) => {
            const block = body.decode(rowAt(event.target, event.clientY)?.id ?? "");
            pressed.current = block?.id;
            const handle = event.target instanceof Element && event.target.closest("button");
            if (!handle) body.clear();
          }}
          onPointerUp={() => {
            pressed.current = undefined;
          }}
          onPointerOver={(event) => {
            const from = pressed.current;
            if (from === undefined || (event.buttons & 1) === 0) return;
            const block = body.decode(rowAt(event.target, event.clientY)?.id ?? "");
            if (block === undefined || block.id === from) return;
            body.select(from);
            body.select(block.id, true);
            document.getSelection()?.removeAllRanges();
            listRef.current?.focus({ preventScroll: true });
          }}
          onKeyDown={(event) => {
            if (event.target !== event.currentTarget || body.selected.get().size === 0) return;
            const mod = event.metaKey || event.ctrlKey;
            if (event.key === "ArrowUp" || event.key === "ArrowDown") {
              event.preventDefault();
              const by = event.key === "ArrowUp" ? -1 : 1;
              if (event.shiftKey) {
                body.extend(by);
                return;
              }
              const chosen = body.chosen;
              const edge = by < 0 ? chosen[0] : chosen.at(-1);
              const at = entries.findIndex((entry) => entry.id === edge);
              const next = entries[Math.max(0, Math.min(entries.length - 1, at + by))];
              if (next !== undefined) body.select(next.id);
            } else if (event.key === "Backspace" || event.key === "Delete") {
              event.preventDefault();
              body.remove();
            } else if (event.key === "Escape") {
              event.preventDefault();
              body.clear();
            } else if (event.key === "Enter") {
              event.preventDefault();
              const last = body.chosen.at(-1);
              const block = last === undefined ? undefined : body.block(last);
              body.clear();
              if (block !== undefined)
                body.focus(block.id, { start: block.text.length, end: block.text.length });
            } else if (mod && event.key.toLowerCase() === "a") {
              event.preventDefault();
              const first = entries[0];
              const last = entries.at(-1);
              if (first === undefined || last === undefined) return;
              body.select(first.id);
              body.select(last.id, true);
            }
          }}
          onCopy={(event) => {
            if (event.target !== event.currentTarget || body.selected.get().size === 0) return;
            event.preventDefault();
            const { text, blocks } = body.copy();
            event.clipboardData.setData("text/plain", text);
            event.clipboardData.setData(blocksType, blocks);
          }}
          onCut={(event) => {
            if (event.target !== event.currentTarget || body.selected.get().size === 0) return;
            event.preventDefault();
            const { text, blocks } = body.copy();
            event.clipboardData.setData("text/plain", text);
            event.clipboardData.setData(blocksType, blocks);
            body.remove();
          }}
          onPaste={(event) => {
            if (event.target !== event.currentTarget) return;
            event.preventDefault();
            const files = [...event.clipboardData.files];
            const after = body.chosen.at(-1) ?? entries.at(-1)?.id ?? null;
            if (files.length > 0) void body.upload(files, after);
            else
              body.paste(
                after,
                event.clipboardData.getData(blocksType),
                event.clipboardData.getData("text/plain"),
              );
          }}
          onDragOver={onDragOver}
          onDragLeave={(event) => {
            const into = event.relatedTarget;
            if (!(into instanceof Node) || !event.currentTarget.contains(into)) setDrop(undefined);
          }}
          onDrop={onDrop}
        >
          <SelectionBar />
          {placed.get("")?.map((upload) => (
            <UploadView key={upload.token} upload={upload} />
          ))}
          {entries.map((entry) => (
            <Placed key={entry.key} uploads={placed.get(entry.id)}>
              <BlockView
                id={entry.id}
                depth={entry.depth}
                number={entry.number}
                collapsed={entry.collapsed}
                drop={drop?.id === entry.id ? drop.side : undefined}
              />
            </Placed>
          ))}
          {loose.map((upload) => (
            <UploadView key={upload.token} upload={upload} />
          ))}
          <button
            className={styles.tail}
            type="button"
            aria-label="Write at the end"
            tabIndex={-1}
            onClick={() => body.append()}
          >
            {entries.length === 0 ? "Start writing, or type '/' for blocks" : null}
          </button>
        </div>
        <SlashMenu />
        <FormatBar />
      </EditorContext.Provider>
    );
  }),
);

export default EditorPane;
