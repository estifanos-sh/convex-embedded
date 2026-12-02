import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import type { Id } from "~convex/_generated/dataModel";
import { image } from "~local/attachments";

import { Signal } from "../../../lib/signal";

/** Where an upload stands: storing its bytes on the device, or refused with why. */
export type UploadState = { kind: "storing" } | { kind: "failed"; message: string };

/** Where the editor's file route serves an attachment, by its token. */
export const filePath = "/__convex_embedded/file/";

/**
 * A picked, pasted or dropped file being stored on the device and placed as a block: shown at
 * once from the file itself where it will stand, its failure kept on it, never dropped, until a
 * retry stores it (Principle 5).
 */
export class Upload {
  readonly token = crypto.randomUUID();
  readonly state = new Signal<UploadState>({ kind: "storing" });

  constructor(
    private readonly client: ConvexEmbeddedClient,
    private readonly space: Id<"spaces">,
    private readonly page: Id<"pages">,
    readonly file: File,
    public parent: Id<"blocks"> | null,
    public after: Id<"blocks"> | null,
    /** The picked file's own address while it is shown, for an image. */
    readonly preview: string | undefined,
    readonly width: number,
    readonly height: number,
  ) {}

  /** The block it is placed beside was refiled from `minted` to `hosted`. */
  moved(minted: Id<"blocks">, hosted: Id<"blocks">): void {
    if (this.parent === minted) this.parent = hosted;
    if (this.after === minted) this.after = hosted;
  }

  /** The address the image block will name. */
  get url(): string {
    return `${filePath}${encodeURIComponent(this.token)}`;
  }

  /**
   * Stores the bytes with `ctx.storage` and places the block in one local action
   * (`local/attachments:image`), offline included: the device uploads the file before the
   * block's replay reaches the deployment. Resolves with the block's id, or `undefined` refused.
   */
  async store(): Promise<string | undefined> {
    this.state.write({ kind: "storing" });
    try {
      return await this.client.action(image, {
        bytes: await this.file.arrayBuffer(),
        contentType: this.file.type || "application/octet-stream",
        space: this.space,
        page: this.page,
        name: this.file.name,
        token: this.token,
        parent: this.parent,
        after: this.after,
        width: this.width,
        height: this.height,
      });
    } catch (error) {
      this.state.write({
        kind: "failed",
        message: error instanceof Error ? error.message : String(error),
      });
      return undefined;
    }
  }
}
