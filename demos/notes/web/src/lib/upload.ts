import type { Blocks } from "../../../lib/blocks";
import type { Failure } from "../../../lib/failure";
import { Signal } from "../../../lib/signal";
import { upload } from "./client";

/** Where an upload stands: storing its bytes on the device, or refused with why. */
export type UploadState = { kind: "unstored" } | { kind: "failed"; failure: Failure };

/**
 * A picked, pasted or dropped file being stored on the device and placed as a block: shown at
 * once from the file itself where it will stand, its failure kept on it, never dropped, until a
 * retry stores it (Principle 5).
 */
export class Upload {
  readonly token = crypto.randomUUID();
  readonly state = new Signal<UploadState>({ kind: "unstored" });

  constructor(
    /** The body it is placed in, which says a refusal as the editor does. */
    private readonly body: { readonly blocks: Blocks; refusal(error: unknown): Failure },
    readonly file: File,
    /** The key of the block it goes under, the body when null. */
    readonly parent: string | null,
    /** The key of the block it goes after, first when null. */
    readonly after: string | null,
    /** The picked file's own address while it is shown, for an image. */
    readonly preview: string | undefined,
    readonly width: number,
    readonly height: number,
  ) {}

  /** Lets the picked file's address go once the upload is no longer shown. */
  release(): void {
    if (this.preview !== undefined) URL.revokeObjectURL(this.preview);
  }

  /**
   * Posts the bytes to an address the device answers and places the block, offline included.
   * Resolves with the block's id, or `undefined` refused.
   */
  async store(): Promise<string | undefined> {
    this.state.write({ kind: "unstored" });
    const { file } = this;
    const contentType = file.type || "application/octet-stream";
    try {
      return await this.body.blocks.attach(
        upload,
        file,
        { parent: this.parent, after: this.after },
        { token: this.token, name: file.name, contentType, width: this.width, height: this.height },
      );
    } catch (error) {
      this.state.write({ kind: "failed", failure: this.body.refusal(error) });
      return undefined;
    }
  }
}
