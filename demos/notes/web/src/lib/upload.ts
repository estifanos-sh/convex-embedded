import { ConvexError } from "convex/values";

import { decodeUploaded, fileUrl, type Blocks } from "../../../lib/blocks";
import { Signal } from "../../../lib/signal";
import { upload } from "./client";

/** Where an upload stands: storing its bytes on the device, or refused with why. */
export type UploadState = { kind: "unstored" } | { kind: "failed" };

/**
 * A picked, pasted or dropped file being stored on the device and placed as a block: shown at
 * once from the file itself where it will stand, its failure kept on it, never dropped, until a
 * retry stores it (Principle 5).
 */
export class Upload {
  readonly token = crypto.randomUUID();
  readonly state = new Signal<UploadState>({ kind: "unstored" });

  constructor(
    private readonly blocks: Blocks,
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

  /** The address the image block will name. */
  get url(): string {
    return fileUrl(this.token);
  }

  /**
   * Posts the bytes to an address the device answers and places the block, offline included.
   * Resolves with the block's id, or `undefined` refused.
   */
  async store(): Promise<string | undefined> {
    this.state.write({ kind: "unstored" });
    try {
      const { file } = this;
      const contentType = file.type || "application/octet-stream";
      const answer = await upload(await this.blocks.uploadUrl(), {
        method: "POST",
        headers: { "Content-Type": contentType },
        body: file,
      });
      const storage = decodeUploaded(await answer.json());
      if (storage === undefined) throw new ConvexError({ code: "NOT_UPLOADED", name: file.name });
      return await this.blocks.image({ parent: this.parent, after: this.after }, this.token, {
        storage,
        token: this.token,
        name: file.name,
        contentType,
        width: this.width,
        height: this.height,
      });
    } catch {
      this.state.write({ kind: "failed" });
      return undefined;
    }
  }
}
