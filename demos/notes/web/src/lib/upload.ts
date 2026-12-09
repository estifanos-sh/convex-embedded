import type { Id } from "~convex/_generated/dataModel";

import { Signal } from "../../../lib/signal";
import type { Blocks } from "./blocks";

/** Where an upload stands: storing its bytes on the device, or refused with why. */
export type UploadState = { kind: "unstored" } | { kind: "failed"; message: string };

/** Where the editor's file route serves an attachment, by its token. */
export const filePath = "/__convex_embedded/file/";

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
   * Stores the bytes and places the block, offline included (`Blocks.store`). Resolves with the
   * block's id, or `undefined` refused.
   */
  async store(): Promise<string | undefined> {
    this.state.write({ kind: "unstored" });
    try {
      return await this.blocks.store({
        file: this.file,
        token: this.token,
        place: { parent: this.parent, after: this.after },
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
