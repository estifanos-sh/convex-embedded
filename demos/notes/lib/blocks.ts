import type { ConvexReactClient } from "convex/react";

import { api } from "../convex/_generated/api.ts";
import type { Id } from "../convex/_generated/dataModel.ts";
import type { Props } from "./kinds.ts";
import type { MarkValue, Rich } from "./rich.ts";

type BlockId = Id<"blocks">;

/** Where a new block goes: under `parent` (the body when null), after `after` (first when null). */
export type Place = { readonly parent: BlockId | null; readonly after: BlockId | null };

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

  /** The input changed from `base`, the text it showed, to `next`. */
  type(id: BlockId, base: string | undefined, next: string): Promise<null> {
    return this.client.mutation(api.blocks.type, {
      space: this.space,
      id,
      text: next,
      ...(base === undefined ? {} : { base }),
    });
  }

  /** `key` set to `value` over the UTF-16 offsets `from` to `to` of `base`, or cleared on `null`. */
  mark(id: BlockId, base: string, from: number, to: number, key: string, value: MarkValue) {
    return this.client.mutation(api.blocks.mark, {
      space: this.space,
      id,
      base,
      from,
      to,
      key,
      value,
    });
  }

  edit(id: BlockId, content: Rich) {
    return this.client.mutation(api.blocks.edit, { space: this.space, id, content });
  }

  set(id: BlockId, type: string, props: Props) {
    return this.client.mutation(api.blocks.set, { id, type, props });
  }

  convert(id: BlockId, type: string, props: Props, strip: string) {
    return this.client.mutation(api.blocks.convert, {
      space: this.space,
      id,
      type,
      props,
      strip,
    });
  }

  insert(place: Place, type: string, props: Props, text: string): Promise<BlockId> {
    return this.client.mutation(api.blocks.insert, {
      space: this.space,
      page: this.page,
      ...place,
      type,
      props,
      text,
    });
  }

  /** Enter at `at` of `base`: the new block takes `next`'s kind and the text after `at`. */
  split(
    id: BlockId,
    at: number,
    next: { type: string; props: Props },
    base: string,
  ): Promise<BlockId> {
    return this.client.mutation(api.blocks.split, { space: this.space, id, at, ...next, base });
  }

  merge(id: BlockId, into: BlockId) {
    return this.client.mutation(api.blocks.merge, { id, into });
  }

  indent(id: BlockId) {
    return this.client.mutation(api.blocks.indent, { id });
  }

  outdent(id: BlockId) {
    return this.client.mutation(api.blocks.outdent, { id });
  }

  move(id: BlockId, parent: BlockId | null, after: BlockId | null) {
    return this.client.mutation(api.blocks.move, { id, parent, after });
  }

  remove(ids: BlockId[]) {
    return this.client.mutation(api.blocks.remove, { ids });
  }

  /** An address the device answers a file's bytes at, offline included. */
  uploadUrl(): Promise<string> {
    return this.client.mutation(api.files.generateUploadUrl, {});
  }

  /**
   * The stored file placed as an image or file block. `blocks:image` seals a private space's file,
   * so its bytes leave the device only as ciphertext (docs/spec/fields/sealed.yaml, File, Attached).
   */
  image(place: Place, file: Attached): Promise<BlockId> {
    return this.client.mutation(api.blocks.image, {
      space: this.space,
      page: this.page,
      ...place,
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
