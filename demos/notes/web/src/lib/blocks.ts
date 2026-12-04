import type { Value } from "convex/values";

import type { Id } from "~convex/_generated/dataModel";

import type { Props } from "../../../lib/kinds";
import type { Mark, Rich } from "../../../lib/rich";

type BlockId = Id<"blocks">;

/** Where a new block goes: under `parent` (the body when null), after `after` (first when null). */
export type Place = { readonly parent: BlockId | null; readonly after: BlockId | null };

/** A file stored on this device and placed as an image or file block. */
export type Stored = {
  readonly file: File;
  readonly token: string;
  readonly place: Place;
  readonly width: number;
  readonly height: number;
};

/**
 * Every intent the editor sends about a page's body. A shared space's blocks run the text math in
 * their replicated handlers (`convex/blocks.ts`); a private space's run it on the device over the
 * plaintext (`local/blocks.ts`), since a handler sees a sealed block only as its envelope
 * (docs/spec/fields/sealed.yaml, Blind). Order, nesting and deletes are plain in both.
 */
export interface Blocks {
  /**
   * A keystroke: the input changed from `base`, the text it showed, to `next`. Called as the key is
   * typed, never held: the handler lays the change onto the text the device holds when it runs.
   */
  type(id: BlockId, base: string | undefined, next: string): Promise<unknown>;
  /** `key` set to `value` over the UTF-16 offsets `from` to `to` of `base`, or cleared on `null`. */
  mark(
    id: BlockId,
    base: string,
    from: number,
    to: number,
    key: string,
    value: Value,
  ): Promise<unknown>;
  set(id: BlockId, type: string, props: Props): Promise<unknown>;
  convert(id: BlockId, type: string, props: Props, strip: string): Promise<unknown>;
  insert(place: Place, type: string, props: Props, content: Rich): Promise<BlockId>;
  /** Enter at `at` of `base`; `rest` holds the marks the new block's text keeps. */
  split(
    id: BlockId,
    at: number,
    next: { type: string; props: Props },
    base: string,
    rest: readonly Mark[],
  ): Promise<BlockId>;
  merge(id: BlockId, into: BlockId): Promise<unknown>;
  indent(id: BlockId): Promise<unknown>;
  outdent(id: BlockId): Promise<unknown>;
  move(id: BlockId, parent: BlockId | null, after: BlockId | null): Promise<unknown>;
  remove(ids: BlockId[]): Promise<unknown>;
  /** Stores the file's bytes and places its block, offline included; answers the block's id. */
  store(stored: Stored): Promise<string>;
}
