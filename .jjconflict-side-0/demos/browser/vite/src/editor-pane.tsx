import "@blocknote/core/fonts/inter.css";
import "@blocknote/ariakit/style.css";

import {
  forwardRef,
  memo,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
  type ReactElement,
  type RefObject,
} from "react";
import type { Block, PartialBlock } from "@blocknote/core";
import { filterSuggestionItems } from "@blocknote/core/extensions";
import { BlockNoteView } from "@blocknote/ariakit";
import {
  getDefaultReactSlashMenuItems,
  useCreateBlockNote,
  useEditorChange,
} from "@blocknote/react";

import type { Id } from "~convex/_generated/dataModel";

import { useBodyDocument } from "./lib/body";
import type { EditorStatus } from "./lib/editor";

type SlashPaletteState = { blockId: string; query: string; x: number; y: number };
type SlashPaletteItem = ReturnType<typeof getDefaultReactSlashMenuItems>[number];
type MediaBlockType = "audio" | "file" | "image" | "video";
type PendingUploadBlock = {
  blockId: string;
  documentId: Id<"documents">;
  type: MediaBlockType;
};

const uploadAccept = "image/*,audio/*,video/*,application/pdf,text/plain";
const mediaUploadAccept: Record<MediaBlockType, string> = {
  audio: "audio/*",
  file: "*/*",
  image: "image/*",
  video: "video/*",
};
const emptyBlocks: PartialBlock[] = [{ type: "paragraph", content: "" }];

export interface EditorPaneHandle {
  close: () => Promise<void>;
  flush: () => Promise<void>;
  flushCommits: () => Promise<void>;
  focus: () => void;
  selectFile: () => void;
}

interface EditorPaneProps {
  documentId: Id<"documents">;
  empty: ReactElement;
  onStatusChange: (status: EditorStatus | null) => void;
  reopenNonce: number;
  panelRef: RefObject<HTMLElement | null>;
  reportError: (message: string) => void;
  resolveFileUrl: (url: string) => Promise<string>;
  uploadFile: (file: File) => Promise<string>;
}

const EditorPane = memo(
  forwardRef<EditorPaneHandle, EditorPaneProps>(function EditorPane(props, ref): ReactElement {
    const body = useBodyDocument(props.documentId, props.reopenNonce, props.reportError);
    const {
      binding,
      close,
      error: bodyError,
      flush,
      flushCommits,
      pending: bodyPending,
      retry: retryBody,
      status,
    } = body;
    useEffect(() => props.onStatusChange(status), [props.onStatusChange, status]);
    const editorFocusedRef = useRef(false);
    const uploadInputRef = useRef<HTMLInputElement | null>(null);
    const pendingUploadBlockRef = useRef<PendingUploadBlock | null>(null);
    const slashFrameRef = useRef<number | undefined>(undefined);
    const bodyKey = binding?.key ?? "unbound";
    const editor = useCreateBlockNote(
      {
        disableExtensions: binding ? binding.extension.disableExtensions : undefined,
        extensions: binding ? binding.extension.extensions : undefined,
        initialContent: emptyBlocks,
        resolveFileUrl: props.resolveFileUrl,
        uploadFile: props.uploadFile,
      },
      [bodyKey, props.resolveFileUrl, props.uploadFile],
    );
    const [slashPalette, setSlashPalette] = useState<SlashPaletteState | null>(null);
    const [slashIndex, setSlashIndex] = useState(0);
    const defaultSlashItems = useMemo(() => getDefaultReactSlashMenuItems(editor), [editor]);
    const slashItems = useMemo(
      () => (slashPalette ? filterSuggestionItems(defaultSlashItems, slashPalette.query) : []),
      [defaultSlashItems, slashPalette],
    );

    const selectFile = useCallback(() => {
      pendingUploadBlockRef.current = null;
      const input = uploadInputRef.current;
      if (input !== null) {
        input.accept = uploadAccept;
        input.click();
      }
    }, []);

    useImperativeHandle(
      ref,
      () => ({
        close,
        flush,
        flushCommits,
        focus: () => editor.focus(),
        selectFile,
      }),
      [close, editor, flush, flushCommits, selectFile],
    );

    useEffect(() => {
      editor.isEditable = binding !== null && !bodyPending && bodyError === null;
    }, [binding, bodyError, bodyPending, editor]);

    useEffect(() => {
      const onFocusIn = (event: FocusEvent): void => {
        editorFocusedRef.current =
          event.target instanceof Element && event.target.closest(".bn-editor") !== null;
      };
      document.addEventListener("focusin", onFocusIn);
      return () => document.removeEventListener("focusin", onFocusIn);
    }, []);

    useEffect(() => {
      if (binding === null || bodyError !== null || bodyPending || !editorFocusedRef.current)
        return;
      const restore = window.setTimeout(() => {
        const last = editor.document.at(-1);
        if (last) editor.setTextCursorPosition(last, "end");
        editor.focus();
      }, 0);
      return () => window.clearTimeout(restore);
    }, [binding, bodyError, bodyPending, editor]);

    const updateSlashPalette = useCallback(
      (currentEditor: typeof editor) => {
        const query = slashQueryFromEditor(currentEditor);
        if (slashFrameRef.current !== undefined) window.cancelAnimationFrame(slashFrameRef.current);
        if (query === null) {
          setSlashPalette(null);
          return;
        }
        const blockId = currentEditor.getTextCursorPosition().block.id;
        slashFrameRef.current = window.requestAnimationFrame(() => {
          const panel = props.panelRef.current?.getBoundingClientRect();
          const selection = window.getSelection();
          const cursor =
            selection && selection.rangeCount > 0
              ? selection.getRangeAt(0).getBoundingClientRect()
              : undefined;
          const panelWidth = panel?.width ?? window.innerWidth;
          const panelHeight = panel?.height ?? window.innerHeight;
          const x = Math.max(
            12,
            Math.min(
              (cursor?.left ?? (panel?.left ?? 0) + 48) - (panel?.left ?? 0),
              panelWidth - 372,
            ),
          );
          const y = Math.max(
            70,
            Math.min(
              (cursor?.bottom ?? (panel?.top ?? 0) + 120) - (panel?.top ?? 0) + 8,
              panelHeight - 340,
            ),
          );
          setSlashPalette((current) => {
            if (current?.query !== query || current.blockId !== blockId) setSlashIndex(0);
            return { blockId, query, x, y };
          });
        });
      },
      [props.panelRef],
    );

    const runSlashItem = useCallback(
      (item: SlashPaletteItem) => {
        const block =
          (slashPalette ? editor.getBlock(slashPalette.blockId) : undefined) ??
          editor.getTextCursorPosition().block;
        editor.setTextCursorPosition(block);
        setSlashPalette(null);
        const menu = editor.dictionary.slash_menu;
        const mediaType: MediaBlockType | null =
          item.title === menu.image.title
            ? "image"
            : item.title === menu.video.title
              ? "video"
              : item.title === menu.audio.title
                ? "audio"
                : item.title === menu.file.title
                  ? "file"
                  : null;
        if (mediaType !== null) {
          editor.updateBlock(block, { content: "" });
          pendingUploadBlockRef.current = {
            blockId: block.id,
            documentId: props.documentId,
            type: mediaType,
          };
          const input = uploadInputRef.current;
          if (input !== null) {
            input.accept = mediaUploadAccept[mediaType];
            input.click();
          }
          return;
        }
        if (slashPalette?.query) editor.updateBlock(block, { content: "/" });
        item.onItemClick();
      },
      [editor, props.documentId, slashPalette],
    );

    useEffect(() => {
      if (slashPalette === null) return;
      const onKeyDown = (event: KeyboardEvent): void => {
        if (event.key === "Escape") {
          event.preventDefault();
          setSlashPalette(null);
        } else if (event.key === "ArrowDown" && slashItems.length > 0) {
          event.preventDefault();
          setSlashIndex((current) => (current + 1) % slashItems.length);
        } else if (event.key === "ArrowUp" && slashItems.length > 0) {
          event.preventDefault();
          setSlashIndex((current) => (current - 1 + slashItems.length) % slashItems.length);
        } else if (event.key === "Enter" && slashItems[slashIndex]) {
          event.preventDefault();
          runSlashItem(slashItems[slashIndex]);
        }
      };
      document.addEventListener("keydown", onKeyDown, true);
      return () => document.removeEventListener("keydown", onKeyDown, true);
    }, [runSlashItem, slashIndex, slashItems, slashPalette]);

    useEditorChange((currentEditor) => {
      if (binding === null) return;
      updateSlashPalette(currentEditor);
    }, editor);

    useEffect(() => {
      return () => {
        if (slashFrameRef.current !== undefined) window.cancelAnimationFrame(slashFrameRef.current);
      };
    }, []);

    const insertUploadedFile = useCallback(
      async (file: File) => {
        const pendingBlock = pendingUploadBlockRef.current;
        const documentId = pendingBlock?.documentId ?? props.documentId;
        const anchor = pendingBlock === null ? editor.getTextCursorPosition().block : null;
        try {
          const url = await props.uploadFile(file);
          if (documentId !== props.documentId) {
            throw new Error("The active document changed before the file was inserted.");
          }
          if (pendingBlock !== null) {
            editor.updateBlock(pendingBlock.blockId, {
              type: pendingBlock.type,
              props: { name: file.name, url },
            } as PartialBlock);
            return;
          }
          const type = file.type.startsWith("image/")
            ? "image"
            : file.type.startsWith("audio/")
              ? "audio"
              : file.type.startsWith("video/")
                ? "video"
                : "file";
          editor.insertBlocks(
            [{ type, props: { name: file.name, url } } as PartialBlock],
            anchor!,
            "after",
          );
        } catch (error) {
          props.reportError(error instanceof Error ? error.message : String(error));
        } finally {
          pendingUploadBlockRef.current = null;
          if (uploadInputRef.current) {
            uploadInputRef.current.accept = uploadAccept;
            uploadInputRef.current.value = "";
          }
        }
      },
      [editor, props.documentId, props.reportError, props.uploadFile],
    );

    if (binding === null) return props.empty;
    return (
      <>
        <input
          ref={uploadInputRef}
          className="sr-only"
          type="file"
          accept={uploadAccept}
          onChange={(event) => {
            const file = event.currentTarget.files?.[0];
            if (file) void insertUploadedFile(file);
          }}
        />
        {slashPalette ? (
          <div
            className="commandPalette"
            role="listbox"
            aria-label="Block commands"
            style={{ left: slashPalette.x, top: slashPalette.y }}
          >
            {slashItems.length > 0 ? (
              slashItems.map((item, index) => (
                <div className="commandPaletteEntry" key={`${item.group}:${item.title}`}>
                  {index === 0 || slashItems[index - 1]?.group !== item.group ? (
                    <div className="commandPaletteGroup">{item.group}</div>
                  ) : null}
                  <button
                    className="commandPaletteItem"
                    type="button"
                    role="option"
                    aria-selected={index === slashIndex}
                    onMouseDown={(event) => event.preventDefault()}
                    onClick={() => runSlashItem(item)}
                  >
                    <span className="commandPaletteIcon">{item.icon}</span>
                    <span className="commandPaletteCopy">
                      <strong>{item.title}</strong>
                      {item.subtext ? <small>{item.subtext}</small> : null}
                    </span>
                    {item.badge ? <kbd>{item.badge}</kbd> : null}
                  </button>
                </div>
              ))
            ) : (
              <div className="commandPaletteEmpty">No matching commands</div>
            )}
          </div>
        ) : null}
        <div className="editor-shell documentEnter" aria-busy={bodyPending} key={bodyKey}>
          {bodyError === null ? (
            <BlockNoteView
              editor={editor}
              data-theming-css-demo
              emojiPicker={false}
              filePanel={false}
              formattingToolbar={false}
              linkToolbar={false}
              sideMenu={false}
              slashMenu={false}
              tableHandles={false}
              theme="dark"
            />
          ) : (
            <div className="editorLoadError" role="alert">
              <strong>This document could not be opened.</strong>
              <span>{bodyError}</span>
              <button className="textButton" type="button" onClick={retryBody}>
                Retry opening
              </button>
            </div>
          )}
        </div>
      </>
    );
  }),
);

export default EditorPane;

function blockText(block: PartialBlock | Block): string {
  const content = "content" in block ? block.content : undefined;
  if (typeof content === "string") return content;
  if (!Array.isArray(content)) return "";
  return content
    .map((item) => {
      if (typeof item === "string") return item;
      if (item && typeof item === "object" && "text" in item) {
        const text = (item as { text?: unknown }).text;
        return typeof text === "string" ? text : "";
      }
      return "";
    })
    .join("");
}

function slashQueryFromEditor(editor: {
  getTextCursorPosition(): { block: Block };
}): string | null {
  try {
    const text = blockText(editor.getTextCursorPosition().block);
    const match = /^\/([^\n]*)$/.exec(text);
    return match?.[1] ?? null;
  } catch {
    return null;
  }
}
