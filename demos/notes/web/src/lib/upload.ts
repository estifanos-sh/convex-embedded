import type { Blocks } from "../../../lib/blocks";
import type { Failure } from "../../../lib/failure";
import { Upload as Stored } from "../../../lib/upload";
import { upload } from "./client";

/** An image's own picture while it is stored: the picked file's address and its size in pixels. */
export type Preview = { readonly url: string; readonly width: number; readonly height: number };

/**
 * A picked, pasted or dropped file in the browser, shown at once from the file itself where its
 * block will stand ({@link Stored}).
 */
export class Upload extends Stored<File> {
  constructor(
    body: { readonly blocks: Blocks; refusal(error: unknown): Failure },
    file: File,
    /** The key of the block it goes under, the body when null. */
    readonly parent: string | null,
    /** The key of the block it goes after, first when null. */
    readonly after: string | null,
    /** An image's picture, `undefined` for any other file. */
    readonly preview: Preview | undefined,
  ) {
    super(
      body,
      upload,
      {
        token: crypto.randomUUID(),
        name: file.name,
        contentType: file.type || "application/octet-stream",
        width: preview?.width ?? 0,
        height: preview?.height ?? 0,
      },
      () => file,
    );
  }

  /** Lets the picked file's address go once the upload is no longer shown. */
  release(): void {
    if (this.preview !== undefined) URL.revokeObjectURL(this.preview.url);
  }
}
