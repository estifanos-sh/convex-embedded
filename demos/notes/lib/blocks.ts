import type { ConvexReactClient } from "convex/react";
import { ConvexError } from "convex/values";

import { api } from "../convex/_generated/api.ts";
import type { Id } from "../convex/_generated/dataModel.ts";
import type { Props } from "./kinds.ts";
import { converted, inserted, merged, parted } from "./laid.ts";
import type { MarkValue, Rich } from "./rich.ts";

type BlockId = Id<"blocks">;

/**
 * Where a new block goes: under the block keyed `parent` (the body when null), after the block
 * keyed `after` (first when null).
 */
export type Place = { readonly parent: string | null; readonly after: string | null };

/** Where the device's file route serves an attachment, by its token. */
const filePath = "/__convex_embedded/file/";

/** The address an attachment's block names: the file route's, by its token. */
export function fileUrl(token: string): string {
  return `${filePath}${encodeURIComponent(token)}`;
}

/** The token an attachment's address names, when it is one the file route serves. */
export function decodeFileToken(url: string): string | undefined {
  if (!url.startsWith(filePath)) return undefined;
  try {
    return decodeURIComponent(url.slice(filePath.length));
  } catch {
    return undefined;
  }
}

/** The storage id an upload URL's answer names, as Convex's upload answers `{ storageId }`. */
export function decodeUploaded(input: unknown): Id<"_storage"> | undefined {
  if (typeof input !== "object" || input === null || !("storageId" in input)) return undefined;
  const { storageId } = input;
  return stored(storageId) ? storageId : undefined;
}

function stored(id: unknown): id is Id<"_storage"> {
  return typeof id === "string" && id !== "";
}

/** A file the device stored under `token`, and how its block shows it. */
export type Attached = {
  readonly storage: Id<"_storage">;
  readonly token: string;
  readonly name: string;
  readonly contentType: string;
  readonly width: number;
  readonly height: number;
};

/** A POST to an upload address, answered as `fetch` answers: the client's `UploadFetch`. */
export type Post<B> = (
  url: string,
  init: { method: "POST"; headers: Record<string, string>; body: B },
) => Promise<{ readonly ok: boolean; json(): Promise<unknown> }>;

/**
 * A page's block writes, each one replicated mutation the client orders and keeps from its call.
 * The text math runs in the handler's `ctx.open`, over a shared block's text merged per character
 * and over a private block's sealed text on this device (docs/spec/fields/sealed.yaml, Opened).
 * An insert or split seeds characters alone, so a block's marks are an `edit` after it
 * (docs/spec/fields/kinds.yaml, Rich).
 */
export class Blocks {
  constructor(
    private readonly client: Pick<ConvexReactClient, "mutation">,
    readonly space: Id<"spaces">,
    readonly page: Id<"pages">,
  ) {}

  /** The input of the block keyed `block` changed from `base`, the text it showed, to `next`. */
  type(block: string, base: string | undefined, next: string): Promise<null> {
    return this.client.mutation(api.blocks.type, {
      space: this.space,
      block,
      text: next,
      ...(base === undefined ? {} : { base }),
    });
  }

  /** `key` set to `value` over the UTF-16 offsets `from` to `to` of `base`, or cleared on `null`. */
  mark(block: string, base: string, from: number, to: number, key: string, value: MarkValue) {
    return this.client.mutation(api.blocks.mark, {
      space: this.space,
      block,
      base,
      from,
      to,
      key,
      value,
    });
  }

  edit(block: string, content: Rich) {
    return this.client.mutation(api.blocks.edit, { space: this.space, block, content });
  }

  /** The cell at `column` of the table row keyed `row` in the block keyed `block` set to `text`. */
  cell(block: string, row: string, column: number, text: string): Promise<null> {
    return this.client.mutation(api.blocks.cell, { space: this.space, block, row, column, text });
  }

  set(block: string, type: string, props: Props) {
    return this.client.mutation(api.blocks.set, { block, type, props });
  }

  convert(block: string, type: string, props: Props, strip: string) {
    return this.client.mutation(
      api.blocks.convert,
      { space: this.space, block, type, props, strip },
      { optimisticUpdate: converted(this.page, block, type, props, strip) },
    );
  }

  /** A block of `text` at `place`, made under `key`. */
  insert(place: Place, key: string, type: string, props: Props, text: string): Promise<BlockId> {
    return this.client.mutation(
      api.blocks.insert,
      { space: this.space, page: this.page, ...place, key, type, props, text },
      {
        optimisticUpdate: inserted(
          this.space,
          this.page,
          place.parent,
          place.after,
          key,
          type,
          props,
          text,
        ),
      },
    );
  }

  /**
   * Enter at `at` of `base` in the block keyed `block`: the new block, made under `key`, takes
   * `next`'s kind and the text after `at`.
   */
  split(
    block: string,
    at: number,
    key: string,
    next: { type: string; props: Props },
    base: string,
  ): Promise<BlockId> {
    return this.client.mutation(
      api.blocks.split,
      { space: this.space, block, at, key, ...next, base },
      { optimisticUpdate: parted(this.page, block, at, key, next.type, next.props, base) },
    );
  }

  merge(block: string, into: string) {
    return this.client.mutation(
      api.blocks.merge,
      { block, into },
      { optimisticUpdate: merged(this.page, block, into) },
    );
  }

  indent(block: string) {
    return this.client.mutation(api.blocks.indent, { block });
  }

  outdent(block: string) {
    return this.client.mutation(api.blocks.outdent, { block });
  }

  move(block: string, parent: string | null, after: string | null) {
    return this.client.mutation(api.blocks.move, { block, parent, after });
  }

  remove(blocks: string[]) {
    return this.client.mutation(api.blocks.remove, { blocks });
  }

  /** An address the device answers a file's bytes at, offline included. */
  uploadUrl(): Promise<string> {
    return this.client.mutation(api.files.generateUploadUrl, {});
  }

  /**
   * `body`, a file's bytes, posted through `post` to an address the device answers (offline
   * included), then placed at `place` as a block keyed by the file's token; a post that names no
   * stored file is refused `NOT_UPLOADED`.
   */
  async attach<B>(
    post: Post<B>,
    body: B,
    place: Place,
    file: Omit<Attached, "storage">,
  ): Promise<BlockId> {
    const answer = await post(await this.uploadUrl(), {
      method: "POST",
      headers: { "Content-Type": file.contentType },
      body,
    });
    const storage = answer.ok ? decodeUploaded(await answer.json()) : undefined;
    if (storage === undefined) throw new ConvexError({ code: "NOT_UPLOADED", name: file.name });
    return this.image(place, file.token, { ...file, storage });
  }

  /**
   * The stored file placed as an image or file block. `blocks:image` seals a private space's file,
   * so its bytes leave the device only as ciphertext (docs/spec/fields/sealed.yaml, File, Attached).
   */
  image(place: Place, key: string, file: Attached): Promise<BlockId> {
    return this.client.mutation(api.blocks.image, {
      space: this.space,
      page: this.page,
      ...place,
      key,
      token: file.token,
      file: file.storage,
      type: file.contentType.startsWith("image/") ? "image" : "file",
      props: {
        backgroundColor: "default",
        caption: "",
        height: file.height,
        name: file.name,
        previewWidth: file.width,
        showPreview: true,
        textAlignment: "left",
        url: fileUrl(file.token),
        width: file.width,
      },
    });
  }
}
