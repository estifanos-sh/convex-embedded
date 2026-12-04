import type { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";
import { ConvexError, type Value } from "convex/values";

import { api } from "~convex/_generated/api";
import type { Id } from "~convex/_generated/dataModel";
import { cut, joined, stripped } from "~convex/lib/blocks";

import type { Props } from "../../../lib/kinds";
import { marked, scalarAt, typed, type Rich } from "../../../lib/rich";
import { shown, Written, type Sealed } from "../../../lib/written";
import { opened, type Block } from "./block";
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
 * A private space's blocks: the editor runs the text math over the plaintext it shows, and each
 * intent writes what it computed through one `blocks:sealed*` mutation, whose call seals it
 * (docs/spec/fields/sealed.yaml, Call), so the client orders and keeps every write from its call,
 * as a shared block's keystroke is kept ({@link Written}). Two writers of one private block race:
 * the head run decides, and the loser keeps a `rejected` revision.
 */
export class SealedBlocks implements Blocks {
  readonly #written = new Written();

  constructor(
    private readonly client: ConvexEmbeddedClient,
    private readonly space: Id<"spaces">,
    private readonly page: Id<"pages">,
  ) {}

  /** `block`'s type and value, its marks laid onto `text`. */
  #value(block: Block, text: string): Sealed {
    const { row } = block;
    const read = this.#written.value(block.key, { type: row.type, value: opened(row) });
    return { type: read.type, value: { ...read.value, content: shown(read.value.content, text) } };
  }

  #write(block: Block, sealed: Sealed): Promise<unknown> {
    const { space } = this;
    const { type, value } = sealed;
    return this.#written.write(
      block.key,
      sealed,
      this.client.mutation(api.blocks.sealedWrite, { space, id: block.id, type, sealed: value }),
    );
  }

  type(block: Block, base: string | undefined, next: string): Promise<unknown> {
    const { type, value } = this.#value(block, base ?? next);
    return this.#write(block, {
      type,
      value: { ...value, content: typed(value.content, base, next) },
    });
  }

  mark(block: Block, base: string, from: number, to: number, key: string, mark: Value) {
    const { type, value } = this.#value(block, base);
    const { text, marks } = value.content;
    const [start = 0, end = 0] = [from, to].map((at) => scalarAt(text, at));
    return this.#write(block, {
      type,
      value: { ...value, content: { text, marks: marked(marks, start, end, key, mark) } },
    });
  }

  set(block: Block, type: string, props: Props): Promise<unknown> {
    const { value } = this.#value(block, block.text);
    return this.#write(block, { type, value: { ...value, props } });
  }

  convert(block: Block, type: string, props: Props, strip: string): Promise<unknown> {
    const { content } = this.#value(block, block.text).value;
    return this.#write(block, {
      type,
      value: { content: stripped(content, strip) ?? content, props },
    });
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
    block: Block,
    at: number,
    next: { type: string; props: Props },
    base: string,
  ): Promise<BlockId> {
    const { space } = this;
    const { type, value } = this.#value(block, base);
    const { head, tail } = cut(value.content, at, base);
    const kept = { type, value: { ...value, content: head } };
    return await this.#written.write(
      block.key,
      kept,
      this.client.mutation(api.blocks.sealedSplit, {
        space,
        id: block.id,
        type: next.type,
        head: kept.value,
        tail: { content: tail, props: next.props },
      }),
    );
  }

  merge(block: Block, into: Block): Promise<unknown> {
    const { space } = this;
    const { content } = this.#value(block, block.text).value;
    const target = this.#value(into, into.text);
    const joins = {
      type: target.type,
      value: { ...target.value, content: joined(target.value.content, content) },
    };
    return this.#written.write(
      into.key,
      joins,
      this.client.mutation(api.blocks.sealedMerge, {
        space,
        id: block.id,
        into: into.id,
        sealed: joins.value,
      }),
    );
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
