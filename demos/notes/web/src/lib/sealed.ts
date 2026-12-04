import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import { ConvexError, type Value } from "convex/values";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import * as local from "~local/blocks";

import type { Props } from "../../../lib/kinds";
import type { Rich } from "../../../lib/rich";
import type { Blocks, Place, Stored } from "./blocks";
import { filePath } from "./upload";

type BlockId = Id<"blocks">;

/** The storage id an upload URL's answer names, as Convex's upload answers `{ storageId }`. */
function decodeUploaded(input: unknown): Id<"_storage"> | undefined {
  if (typeof input !== "object" || input === null || !("storageId" in input)) return undefined;
  const { storageId } = input;
  return named(storageId) ? storageId : undefined;
}

/** `local:split` answers the new block's id as a string, the one its `sealedSplit` wrote. */
function block(id: string): id is BlockId {
  return id !== "";
}

function named(id: unknown): id is Id<"_storage"> {
  return typeof id === "string" && id !== "";
}

/**
 * A private space's blocks: the text math runs in a `local/blocks.ts` action over the plaintext
 * only a member's device opens, which writes the result through a `blocks:sealed*` mutation whose
 * call seals it (docs/spec/fields/sealed.yaml, Call). Two writers of one private block race: the
 * head run decides, and the loser keeps a `rejected` revision.
 */
export class SealedBlocks implements Blocks {
  /**
   * The last action called: each reads the block's plaintext and writes what it computed, so the
   * next starts once it ends, or two would compute on one read and the later write drop the
   * earlier's. A client orders mutations, not actions.
   */
  #last: Promise<unknown> = Promise.resolve();

  constructor(
    private readonly client: ConvexEmbeddedClient,
    private readonly space: Id<"spaces">,
    private readonly page: Id<"pages">,
  ) {}

  #after<T>(call: () => Promise<T>): Promise<T> {
    const run = this.#last.then(call, call);
    this.#last = run;
    return run;
  }

  type(id: BlockId, base: string | undefined, next: string): Promise<unknown> {
    return this.#after(() =>
      this.client.action(local.type, {
        space: this.space,
        id,
        text: next,
        ...(base === undefined ? {} : { base }),
      }),
    );
  }

  mark(id: BlockId, base: string, from: number, to: number, key: string, value: Value) {
    return this.#after(() =>
      this.client.action(local.mark, { space: this.space, id, base, from, to, key, value }),
    );
  }

  set(id: BlockId, type: string, props: Props): Promise<unknown> {
    return this.#after(() => this.client.action(local.set, { space: this.space, id, type, props }));
  }

  convert(id: BlockId, type: string, props: Props, strip: string): Promise<unknown> {
    return this.#after(() =>
      this.client.action(local.convert, { space: this.space, id, type, props, strip }),
    );
  }

  insert(place: Place, type: string, props: Props, content: Rich): Promise<BlockId> {
    return this.client.mutation(api.blocks.insert, {
      space: this.space,
      page: this.page,
      ...place,
      type,
      props: {},
      text: "",
      sealed: { content, props },
    });
  }

  async split(
    id: BlockId,
    at: number,
    next: { type: string; props: Props },
    base: string,
  ): Promise<BlockId> {
    const created = await this.#after(() =>
      this.client.action(local.split, { space: this.space, id, at, next, base }),
    );
    if (!block(created)) throw new ConvexError({ code: "NOT_SPLIT", id });
    return created;
  }

  merge(id: BlockId, into: BlockId): Promise<unknown> {
    return this.#after(() => this.client.action(local.merge, { space: this.space, id, into }));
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
   * Posts the bytes to an upload URL the device answers, and names the file in
   * `blocks:sealedImage`, whose call seals it: its bytes leave the device only as ciphertext, once
   * that call names them (docs/spec/fields/sealed.yaml, File).
   */
  async store(stored: Stored): Promise<string> {
    const { file, token } = stored;
    const contentType = file.type || "application/octet-stream";
    const url = await this.client.mutation(api.files.generateUploadUrl, {});
    const answer = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": contentType },
      body: file,
    });
    const storage = decodeUploaded(await answer.json());
    if (storage === undefined) throw new ConvexError({ code: "NOT_UPLOADED", name: file.name });
    const kind = contentType.startsWith("image/") ? "image" : "file";
    return await this.client.mutation(api.blocks.sealedImage, {
      space: this.space,
      page: this.page,
      ...stored.place,
      token,
      file: storage,
      type: kind,
      sealed: {
        content: { text: "", marks: [] },
        props: {
          backgroundColor: "default",
          caption: "",
          height: stored.height,
          name: file.name,
          previewWidth: stored.width,
          showPreview: true,
          textAlignment: "left",
          url: `${filePath}${encodeURIComponent(token)}`,
          width: stored.width,
        },
      },
    });
  }
}
