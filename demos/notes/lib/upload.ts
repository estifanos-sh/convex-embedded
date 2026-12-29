import type { Attached, Blocks, Place, Post } from "./blocks.ts";
import type { BlockId } from "./editor.ts";
import type { Failure } from "./failure.ts";
import { Signal } from "./signal.ts";

/** Where an upload stands: storing its bytes on the device, or refused with why. */
export type UploadState =
  | { readonly kind: "unstored" }
  | { readonly kind: "failed"; readonly failure: Failure };

/** What an upload's block names of its file: the token it is filed under, its name, type and size. */
export type Described = Omit<Attached, "storage">;

/**
 * A picked, pasted or dropped file being stored on the device and placed as a block, its failure
 * kept on it, never dropped, until a retry stores it (principles.NoLoss). `B` is the host's body
 * for the post: the browser's `File`, React Native's bytes.
 */
export class Upload<B> {
  readonly state = new Signal<UploadState>({ kind: "unstored" });

  constructor(
    /** The body it is placed in, which says a refusal as the editor does. */
    private readonly body: { readonly blocks: Blocks; refusal(error: unknown): Failure },
    private readonly post: Post<B>,
    readonly file: Described,
    /** The file's bytes, read when it is posted. */
    private readonly bytes: () => B,
  ) {}

  get token(): string {
    return this.file.token;
  }

  /**
   * Posts the bytes to an address the device answers and places the block at `place`, offline
   * included. Resolves with the block's id, or `undefined` refused.
   */
  async store(place: Place): Promise<BlockId | undefined> {
    this.state.write({ kind: "unstored" });
    try {
      return await this.body.blocks.attach(this.post, this.bytes(), place, this.file);
    } catch (error) {
      this.state.write({ kind: "failed", failure: this.body.refusal(error) });
      return undefined;
    }
  }
}
