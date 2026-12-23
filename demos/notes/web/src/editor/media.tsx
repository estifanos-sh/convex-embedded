import { useState, type ReactElement } from "react";
import { Dialog } from "@base-ui/react/dialog";
import { useQuery } from "convex/react";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";

import { Icon } from "../icon";
import { useSignal } from "../../../lib/hooks";
import { decodeFileToken } from "../../../lib/blocks";
import { detail } from "../../../lib/failure";
import type { Upload } from "../lib/upload";
import { useEditor } from "./context";
import styles from "./editor.module.css";
import type { Props } from "../../../lib/kinds";
import type { Row } from "../../../lib/opener";

/**
 * Where `url` is read: what `files:resolve` answers (the device's own copy while the bytes are only
 * here, else storage's), `undefined` while it loads.
 */
function useAddress(url: string): string | undefined {
  const token = decodeFileToken(url);
  const resolved = useQuery(api.files.resolve, token === undefined ? "skip" : { token });
  return token === undefined ? url : (resolved ?? undefined);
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
                <Icon name="open" size={18} />
              </button>
              <Dialog.Close className={styles.viewerButton} aria-label="Close">
                <Icon name="close" size={18} />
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
            <span className="spinner" />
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
      <Icon name="file" size={18} />
      <span>{name}</span>
    </a>
  );
}

/**
 * A table: each cell's text in a grid that scrolls sideways, edited in place where the editor takes
 * edits, its text written when the cell loses focus.
 */
export function TableView(props: { id: Id<"blocks">; table: Row["table"] }): ReactElement {
  const { body, editable } = useEditor();
  return (
    <div className={styles.tableScroll} contentEditable={false}>
      <table className={styles.table}>
        <tbody>
          {(props.table ?? []).map(({ _id, cells }, at) => (
            <tr key={_id ?? at}>
              {cells.map((text, column) => (
                <td key={column}>
                  {_id === undefined || !editable ? (
                    text
                  ) : (
                    <input
                      key={text}
                      className={styles.cell}
                      defaultValue={text}
                      aria-label={`Row ${String(at + 1)}, column ${String(column + 1)}`}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") event.currentTarget.blur();
                        if (event.key === "Escape") {
                          event.currentTarget.value = text;
                          event.currentTarget.blur();
                        }
                      }}
                      onBlur={(event) =>
                        body.cell(props.id, _id, column, event.currentTarget.value)
                      }
                    />
                  )}
                </td>
              ))}
            </tr>
          ))}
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
  const { preview } = upload;
  return (
    <div className={styles.row} data-type="upload">
      <span className={styles.handleSpace} />
      <div className={styles.body}>
        <figure className={styles.figure} data-state={state.kind}>
          {preview === undefined ? (
            <div className={styles.file}>
              <Icon name="file" size={18} />
              <span>{upload.file.name}</span>
            </div>
          ) : (
            <div
              className={styles.frame}
              style={{
                aspectRatio: `${String(preview.width)} / ${String(preview.height)}`,
                maxWidth: preview.width,
              }}
            >
              <img
                className={styles.image}
                src={preview.url}
                alt={upload.file.name}
                width={preview.width}
                height={preview.height}
              />
            </div>
          )}
          <figcaption className={styles.uploadState} role="status">
            {state.kind === "unstored" ? (
              <>
                <span className="spinner" />
                Saving on this device
              </>
            ) : (
              <>
                <Icon name="refused" size={16} />
                <span>This file wasn't saved: {detail(state.failure)}</span>
                <button
                  className={styles.uploadButton}
                  type="button"
                  onClick={() => void body.store(upload)}
                >
                  <Icon name="restore" size={16} />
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
