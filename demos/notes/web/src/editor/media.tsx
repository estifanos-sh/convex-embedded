import { useState, type ReactElement } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { useQuery } from "convex/react";
import { FileText, Loader2, RotateCcw, Share2, TriangleAlert, X } from "lucide-react";

import { api } from "~convex/_generated/api";

import { useSignal } from "../lib/signal";
import { filePath, type Upload } from "../lib/upload";
import { useEditor } from "./context";
import styles from "./editor.module.css";
import type { Props } from "./kinds";

/** The token an attachment's address names, when it is one the file route serves. */
function tokenOf(url: string): string | undefined {
  if (!url.startsWith(filePath)) return undefined;
  try {
    return decodeURIComponent(url.slice(filePath.length));
  } catch {
    return undefined;
  }
}

/**
 * Where `url` is read: the picked file while this device shows it, else what `files:resolve`
 * answers (the device's own copy while the bytes are only here, else storage's), `undefined`
 * while it loads.
 */
function useAddress(url: string): string | undefined {
  const { body } = useEditor();
  const preview = body.preview(url);
  const token = tokenOf(url);
  const resolved = useQuery(
    api.files.resolve,
    preview !== undefined || token === undefined ? "skip" : { token },
  );
  return preview ?? (token === undefined ? url : (resolved ?? undefined));
}

function size(props: Props): { width: number; height: number } | undefined {
  const { width, height } = props;
  return typeof width === "number" && typeof height === "number" && width > 0 && height > 0
    ? { width, height }
    : undefined;
}

/** A picture, shown full screen to zoom and share. */
function Viewer(props: { src: string; name: string; onClose: () => void }): ReactElement {
  const [zoomed, setZoomed] = useState(false);
  const share = async (): Promise<void> => {
    const blob = await (await fetch(props.src)).blob();
    const file = new File([blob], props.name || "image", { type: blob.type });
    if (navigator.canShare?.({ files: [file] }) === true) {
      await navigator.share({ files: [file], title: props.name });
      return;
    }
    const link = document.createElement("a");
    link.href = props.src;
    link.download = props.name || "image";
    link.click();
  };
  return (
    <Dialog.Root open onOpenChange={(open) => !open && props.onClose()}>
      <Dialog.Portal>
        <Dialog.Backdrop className={styles.viewerBackdrop} />
        <Dialog.Viewport className={styles.viewer}>
          <Dialog.Popup className={styles.viewerPopup} data-zoomed={zoomed}>
            <Dialog.Title className="sr-only">{props.name || "Image"}</Dialog.Title>
            <div className={styles.viewerBar}>
              <button
                className={styles.viewerButton}
                type="button"
                aria-label="Share"
                onClick={() => void share()}
              >
                <Share2 size={18} />
              </button>
              <Dialog.Close className={styles.viewerButton} aria-label="Close">
                <X size={18} />
              </Dialog.Close>
            </div>
            <img
              className={styles.viewerImage}
              src={props.src}
              alt={props.name}
              onClick={() => setZoomed((current) => !current)}
            />
          </Dialog.Popup>
        </Dialog.Viewport>
      </Dialog.Portal>
    </Dialog.Root>
  );
}

/** An image block at its recorded aspect ratio, so it never moves what is below it as it loads. */
export function ImageView(props: { props: Props }): ReactElement {
  const url = typeof props.props.url === "string" ? props.props.url : "";
  const name = typeof props.props.name === "string" ? props.props.name : "";
  const caption = typeof props.props.caption === "string" ? props.props.caption : "";
  const src = useAddress(url);
  const [viewing, setViewing] = useState(false);
  const pixels = size(props.props);
  return (
    <figure className={styles.figure} contentEditable={false}>
      <div
        className={styles.frame}
        style={
          pixels === undefined
            ? undefined
            : {
                aspectRatio: `${String(pixels.width)} / ${String(pixels.height)}`,
                maxWidth: pixels.width,
              }
        }
      >
        {src === undefined ? (
          <span className={styles.frameLoading}>
            <Loader2 className="spin" size={16} />
          </span>
        ) : (
          <img
            className={styles.image}
            src={src}
            alt={caption || name}
            width={pixels?.width}
            height={pixels?.height}
            decoding="async"
            loading="lazy"
            onClick={() => setViewing(true)}
          />
        )}
      </div>
      {caption ? <figcaption className={styles.caption}>{caption}</figcaption> : null}
      {viewing && src !== undefined ? (
        <Viewer src={src} name={name} onClose={() => setViewing(false)} />
      ) : null}
    </figure>
  );
}

/** A file block: a card that opens the file. */
export function FileView(props: { props: Props }): ReactElement {
  const url = typeof props.props.url === "string" ? props.props.url : "";
  const name = typeof props.props.name === "string" ? props.props.name : "File";
  const src = useAddress(url);
  return (
    <a
      className={styles.file}
      contentEditable={false}
      href={src}
      target="_blank"
      rel="noreferrer"
      aria-disabled={src === undefined}
    >
      <FileText size={18} />
      <span>{name}</span>
    </a>
  );
}

/** A cell's text: BlockNote's inline content, or a cell holding it. */
function cellText(cell: unknown): string {
  if (typeof cell === "string") return cell;
  if (Array.isArray(cell)) return cell.map(cellText).join("");
  if (typeof cell !== "object" || cell === null) return "";
  if ("text" in cell && typeof cell.text === "string") return cell.text;
  if ("content" in cell) return cellText(cell.content);
  return "";
}

/** A table, read only: each cell's text in a grid that scrolls sideways. */
export function TableView(props: { table: unknown }): ReactElement {
  const table = props.table;
  const rows =
    typeof table === "object" && table !== null && "rows" in table && Array.isArray(table.rows)
      ? table.rows
      : [];
  return (
    <div className={styles.tableScroll} contentEditable={false}>
      <table className={styles.table}>
        <tbody>
          {rows.map((row: unknown, at: number) => {
            const cells =
              typeof row === "object" && row !== null && "cells" in row && Array.isArray(row.cells)
                ? row.cells
                : [];
            return (
              <tr key={at}>
                {cells.map((cell: unknown, column: number) => (
                  <td key={column}>{cellText(cell)}</td>
                ))}
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

/** A file being stored: its picture where its block will stand, then its refusal, kept and retryable. */
export function UploadView(props: { upload: Upload }): ReactElement {
  const { body } = useEditor();
  const { upload } = props;
  const state = useSignal(upload.state);
  const pixels = upload.width > 0 && upload.height > 0 ? upload : undefined;
  return (
    <div className={styles.row} data-type="upload">
      <span className={styles.handleSpace} />
      <div className={styles.body}>
        <figure className={styles.figure} data-state={state.kind}>
          {upload.preview === undefined ? (
            <div className={styles.file}>
              <FileText size={18} />
              <span>{upload.file.name}</span>
            </div>
          ) : (
            <div
              className={styles.frame}
              style={
                pixels === undefined
                  ? undefined
                  : {
                      aspectRatio: `${String(pixels.width)} / ${String(pixels.height)}`,
                      maxWidth: pixels.width,
                    }
              }
            >
              <img
                className={styles.image}
                src={upload.preview}
                alt={upload.file.name}
                width={pixels?.width}
                height={pixels?.height}
              />
            </div>
          )}
          <figcaption className={styles.uploadState} role="status">
            {state.kind === "storing" ? (
              <>
                <Loader2 className="spin" size={14} />
                Saving on this device
              </>
            ) : (
              <>
                <TriangleAlert size={14} />
                <span>{state.message}</span>
                <button
                  className={styles.uploadButton}
                  type="button"
                  onClick={() => void body.store(upload)}
                >
                  <RotateCcw size={13} />
                  Retry
                </button>
                <button
                  className={styles.uploadButton}
                  type="button"
                  onClick={() => body.discard(upload)}
                >
                  Discard
                </button>
              </>
            )}
          </figcaption>
        </figure>
      </div>
    </div>
  );
}
