import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import type { Value } from "convex/values";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { image } from "~local/attachments";

import type { Props } from "../../../lib/kinds";
import type { Mark, Rich } from "../../../lib/rich";
import type { Blocks, Place, Stored } from "./blocks";

type BlockId = Id<"blocks">;

/** A shared space's blocks: each intent one replicated mutation, its text merged per character. */
export class PlainBlocks implements Blocks {
  constructor(
    private readonly client: ConvexEmbeddedClient,
    private readonly space: Id<"spaces">,
    private readonly page: Id<"pages">,
  ) {}

  type(id: BlockId, base: string | undefined, next: string): Promise<unknown> {
    return this.client.mutation(api.blocks.type, {
      id,
      text: next,
      ...(base === undefined ? {} : { base }),
    });
  }

  mark(id: BlockId, base: string, from: number, to: number, key: string, value: Value) {
    return this.client.mutation(api.blocks.mark, { id, base, from, to, key, value });
  }

  #edit(id: BlockId, content: Rich): Promise<unknown> {
    return this.client.mutation(api.blocks.edit, { id, content });
  }

  set(id: BlockId, type: string, props: Props): Promise<unknown> {
    return this.client.mutation(api.blocks.set, { id, type, props });
  }

  convert(id: BlockId, type: string, props: Props, strip: string): Promise<unknown> {
    return this.client.mutation(api.blocks.convert, { id, type, props, strip });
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
    id: BlockId,
    at: number,
    next: { type: string; props: Props },
    base: string,
    rest: readonly Mark[],
  ): Promise<BlockId> {
    const created = await this.client.mutation(api.blocks.split, { id, at, next, base });
    if (rest.length > 0) await this.#edit(created, { text: base.slice(at), marks: [...rest] });
    return created;
  }

  merge(id: BlockId, into: BlockId): Promise<unknown> {
    return this.client.mutation(api.blocks.merge, { id, into });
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
   * Stores the bytes with `ctx.storage` and places the block in one local action
   * (`local/attachments:image`): the device uploads the file before the block's replay reaches the
   * deployment.
   */
  async store(stored: Stored): Promise<string> {
    const { file } = stored;
    return await this.client.action(image, {
      bytes: await file.arrayBuffer(),
      contentType: file.type || "application/octet-stream",
      space: this.space,
      page: this.page,
      name: file.name,
      token: stored.token,
      ...stored.place,
      width: stored.width,
      height: stored.height,
    });
  }
}
