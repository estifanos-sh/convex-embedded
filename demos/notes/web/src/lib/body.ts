import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import type { Id } from "~convex/_generated/dataModel";

import type { Blocks } from "../../../lib/blocks";
import { Editor, type BlockId, type Caret, type Copied } from "../../../lib/editor";
import type { Failures } from "../../../lib/failure";
import { paragraph } from "../../../lib/kinds";
import type { Row } from "../../../lib/opener";
import { Signal } from "../../../lib/signal";
import { edge, textOf } from "../editor/text";
import { Block } from "./block";
import { Upload } from "./upload";

/** What the body tells the app about a file it stores. */
export type UploadNotice = {
  fileName: string;
  phase: "queued" | "local" | "failed";
  token: string;
};

/** Copied blocks on the clipboard, under this type beside their plain text. */
export const blocksType = "application/x-convex-embedded-notes-blocks";

function decodeCopied(input: unknown): Copied[] | undefined {
  if (!Array.isArray(input)) return undefined;
  const copied: Copied[] = [];
  for (const item of input) {
    if (typeof item !== "object" || item === null) return undefined;
    const { type, props, text, marks } = item;
    if (typeof type !== "string" || typeof text !== "string" || !Array.isArray(marks))
      return undefined;
    if (typeof props !== "object" || props === null) return undefined;
    copied.push({ type, props, text, marks });
  }
  return copied;
}

/**
 * A page's body in the browser: the shared {@link Editor} over blocks each shown by its own
 * contenteditable input, with the browser's clipboard, arrow keys between blocks, dragged blocks
 * and uploaded files.
 */
export class Body extends Editor<Block> {
  readonly uploads = new Signal<readonly Upload[]>([]);
  /** The formatting bar asks for a link's address. */
  readonly linking = new Signal(false);
  /** The picked images this device stored, by the address their blocks name. */
  readonly #previews = new Map<string, string>();

  constructor(
    client: ConvexEmbeddedClient,
    blocks: Blocks,
    page: Id<"pages">,
    private readonly notify: (notice: UploadNotice) => void,
    failures: Failures,
  ) {
    super(client, blocks, page, failures);
  }

  protected make(row: Row): Block {
    return new Block(this, row, this.blocks);
  }

  protected reach(block: Block, caret: Caret): boolean {
    if (block.element?.isConnected !== true) return false;
    block.focus(caret);
    return true;
  }

  async close(): Promise<void> {
    await this.flush();
    super.close();
    for (const url of this.#previews.values()) URL.revokeObjectURL(url);
    this.#previews.clear();
  }

  /** The input of `block` changed with the caret at `caret`: its text is written and read for a shortcut or a slash. */
  input(block: Block, caret: Caret): void {
    this.typed(block, block.input(), caret);
  }

  /** The picked file an image block's `url` names, while this device shows it. */
  preview(url: string): string | undefined {
    return this.#previews.get(url);
  }

  /**
   * An arrow key at `caret` of `block` that leaves its input: up or down from its first or last
   * line, left from its start or right from its end, to the next block that shows text. Answers
   * whether it moved the caret there; within the input the browser moves it.
   */
  arrow(block: Block, key: string, caret: Caret, shift: boolean): boolean {
    const element = block.element;
    if (element === null || shift) return false;
    const collapsed = caret.start === caret.end;
    const up = key === "ArrowUp" || key === "ArrowLeft";
    const leaves =
      key === "ArrowUp" || key === "ArrowDown"
        ? edge(element, caret, up)
        : key === "ArrowLeft"
          ? collapsed && caret.start === 0
          : key === "ArrowRight" && collapsed && caret.end === textOf(element).length;
    if (!leaves) return false;
    const next = up ? this.previous(block.id) : this.following(block.id);
    if (next === undefined) return false;
    const at = up ? next.text.length : 0;
    this.focus(next.id, { start: at, end: at });
    return true;
  }

  /**
   * Moves `id`, with everything under it, to the gap before or after `target`. A drop inside its
   * own children moves nothing.
   */
  move(id: BlockId, target: BlockId, side: "before" | "after"): void {
    const rest = this.entries.get().filter((entry) => !this.within(id, entry.id));
    const at = rest.findIndex((entry) => entry.id === target);
    if (id === target || at < 0) return;
    this.moveTo(id, at + (side === "after" ? 1 : 0));
  }

  /** The selected blocks as the clipboard holds them: their text, and the blocks themselves. */
  copy(): { text: string; blocks: string } {
    const { copied } = this;
    return {
      text: copied.map((block) => block.text).join("\n"),
      blocks: JSON.stringify(copied),
    };
  }

  /**
   * Pastes copied blocks (or each line of `text` as a paragraph) after `after`, the end of the
   * body when it is null: each block with its marks.
   */
  paste(after: BlockId | null, blocks: string, text: string): void {
    let copied: Copied[] | undefined;
    try {
      copied = blocks === "" ? undefined : decodeCopied(JSON.parse(blocks));
    } catch {
      copied = undefined;
    }
    this.insert(
      after,
      copied ??
        text
          .split(/\r?\n/)
          .map((line) => ({ type: "paragraph", props: paragraph, text: line, marks: [] })),
    );
  }

  /** Stores each file and places it as a block after `after` (the end of the body when null). */
  async upload(files: readonly File[], after: BlockId | null): Promise<void> {
    const last = after ?? this.tail ?? null;
    const parent = this.named(last === null ? null : (this.entry(last)?.parent ?? null));
    let previous = this.named(last);
    for (const file of files) {
      let width = 0;
      let height = 0;
      let preview: string | undefined;
      if (file.type.startsWith("image/")) {
        try {
          const bitmap = await createImageBitmap(file);
          width = bitmap.width;
          height = bitmap.height;
          bitmap.close();
          preview = URL.createObjectURL(file);
        } catch {
          preview = undefined;
        }
      }
      const upload = new Upload(this.blocks, file, parent, previous, preview, width, height);
      if (preview !== undefined) this.#previews.set(upload.url, preview);
      this.uploads.write([...this.uploads.get(), upload]);
      if ((await this.store(upload)) !== undefined) previous = upload.token;
    }
  }

  /** Stores `upload` (again, after a refusal): the block takes its place once placed. */
  async store(upload: Upload): Promise<string | undefined> {
    this.notify({ fileName: upload.file.name, phase: "queued", token: upload.token });
    const id = await upload.store();
    if (id === undefined) {
      this.notify({ fileName: upload.file.name, phase: "failed", token: upload.token });
      return undefined;
    }
    this.notify({ fileName: upload.file.name, phase: "local", token: upload.token });
    this.uploads.write(this.uploads.get().filter((held) => held !== upload));
    return id;
  }

  /** Gives up on a refused upload: the picked file is let go. */
  discard(upload: Upload): void {
    this.uploads.write(this.uploads.get().filter((held) => held !== upload));
    if (upload.preview === undefined) return;
    this.#previews.delete(upload.url);
    URL.revokeObjectURL(upload.preview);
  }
}
