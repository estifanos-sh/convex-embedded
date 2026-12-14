import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import { ConvexError, type Value } from "convex/values";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { image } from "~local/attachments";

import type { Props } from "../../../lib/kinds";
import type { Mark, Rich } from "../../../lib/rich";
import type { Block } from "./block";
import type { Blocks, Place, Stored } from "./blocks";
import { filePath } from "./upload";

type BlockId = Id<"blocks">;

/** The storage id an upload URL's answer names, as Convex's upload answers `{ storageId }`. */
function decodeUploaded(input: unknown): Id<"_storage"> | undefined {
  if (typeof input !== "object" || input === null || !("storageId" in input)) return undefined;
  const { storageId } = input;
  return named(storageId) ? storageId : undefined;
}

function named(id: unknown): id is Id<"_storage"> {
  return typeof id === "string" && id !== "";
}

/**
 * A page's blocks: each intent one replicated mutation, whose text math runs in `ctx.open`, over a
 * shared block's text merged per character and over a private block's sealed text on this device,
 * where the head run decides (docs/spec/fields/sealed.yaml, Opened). Every text it sends is a
 * sealed argument, sealed to the page's space where that space is private (Call).
 */
export class SpaceBlocks implements Blocks {
  constructor(
    private readonly client: ConvexEmbeddedClient,
    private readonly space: Id<"spaces">,
    private readonly page: Id<"pages">,
    private readonly sealed: boolean,
  ) {}

  type(block: Block, base: string | undefined, next: string): Promise<unknown> {
    return this.client.mutation(api.blocks.type, {
      space: this.space,
      id: block.id,
      text: next,
      ...(base === undefined ? {} : { base }),
    });
  }

  mark(block: Block, base: string, from: number, to: number, key: string, value: Value) {
    return this.client.mutation(api.blocks.mark, {
      space: this.space,
      id: block.id,
      base,
      from,
      to,
      key,
      value,
    });
  }

  #edit(id: BlockId, content: Rich): Promise<unknown> {
    return this.client.mutation(api.blocks.edit, { id, content });
  }

  set(block: Block, type: string, props: Props): Promise<unknown> {
    return this.client.mutation(api.blocks.set, { id: block.id, type, props });
  }

  convert(block: Block, type: string, props: Props, strip: string): Promise<unknown> {
    return this.client.mutation(api.blocks.convert, {
      space: this.space,
      id: block.id,
      type,
      props,
      strip,
    });
  }

  /** An insert seeds characters alone, so the marks are the next write (kinds.yaml, Rich). */
  async insert(place: Place, type: string, props: Props, content: Rich): Promise<BlockId> {
    const id = await this.client.mutation(api.blocks.insert, {
      space: this.space,
      page: this.page,
      ...place,
      type,
      props,
      text: content.text,
    });
    if (content.marks.length > 0) await this.#edit(id, content);
    return id;
  }

  async split(
    block: Block,
    at: number,
    next: { type: string; props: Props },
    base: string,
    rest: readonly Mark[],
  ): Promise<BlockId> {
    const created = await this.client.mutation(api.blocks.split, {
      space: this.space,
      id: block.id,
      at,
      ...next,
      base,
    });
    if (rest.length > 0) await this.#edit(created, { text: base.slice(at), marks: [...rest] });
    return created;
  }

  merge(block: Block, into: Block): Promise<unknown> {
    return this.client.mutation(api.blocks.merge, { id: block.id, into: into.id });
  }

  indent(id: BlockId): Promise<unknown> {
    return this.client.mutation(api.blocks.indent, { id });
  }

  outdent(id: BlockId): Promise<unknown> {
    return this.client.mutation(api.blocks.outdent, { id });
  }

  move(id: BlockId, parent: BlockId | null, after: BlockId | null): Promise<unknown> {
    return this.client.mutation(api.blocks.move, { id, parent, after });
  }

  remove(ids: BlockId[]): Promise<unknown> {
    return this.client.mutation(api.blocks.remove, { ids });
  }

  /**
   * Places the file as a block (`blocks:image`). A shared space's file is stored with
   * `ctx.storage` in one local action (`local/attachments:image`), so the device uploads it before
   * the block's replay reaches the deployment; a private one's is posted to an upload URL the
   * device answers, since a file stored here stays plain, and the call naming it seals it: its
   * bytes leave the device only as ciphertext (docs/spec/fields/sealed.yaml, File).
   */
  async store(stored: Stored): Promise<string> {
    const { file, token } = stored;
    const contentType = file.type || "application/octet-stream";
    const props = {
      backgroundColor: "default",
      caption: "",
      height: stored.height,
      name: file.name,
      previewWidth: stored.width,
      showPreview: true,
      textAlignment: "left",
      url: `${filePath}${encodeURIComponent(token)}`,
      width: stored.width,
    };
    const place = { space: this.space, page: this.page, token, ...stored.place };
    if (!this.sealed)
      return await this.client.action(image, {
        ...place,
        bytes: await file.arrayBuffer(),
        contentType,
        props,
      });
    const url = await this.client.mutation(api.files.generateUploadUrl, {});
    const answer = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": contentType },
      body: file,
    });
    const storage = decodeUploaded(await answer.json());
    if (storage === undefined) throw new ConvexError({ code: "NOT_UPLOADED", name: file.name });
    return await this.client.mutation(api.blocks.image, {
      ...place,
      file: storage,
      type: contentType.startsWith("image/") ? "image" : "file",
      props,
    });
  }
}
