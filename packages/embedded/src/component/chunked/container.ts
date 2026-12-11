/**
 * One container of a chunked field as a reader holds it (build2.md §5): its kind, its router, a
 * list's or tree's id index, a keyed container's directory or a rich text's value directory, and
 * the chunks, index chunks, entry chunks and value chunks it read. Each is a `chunkBodies` document by its number, which the field's one
 * `next` counter gives, so one index finds every one, its parts joined ({@link Parted}). A fold
 * reads them through {@link reader}.
 */
import { ConvexError } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { record as recordOf } from "../../lib/record";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Chunk } from "../../sequence/chunk/codec";
import { type Bound, type Chunks, type Content, Fold, type Next } from "../../sequence/chunk/fold";
import { Ids, Index, ItemId } from "../../sequence/chunk/items";
import { Directory } from "../../sequence/chunk/shelves";
import { Slots } from "../../sequence/chunk/slots";
import { Author, type Inc } from "../../sequence/chunk/key";
import { List } from "../../sequence/chunk/list";
import { Router } from "../../sequence/chunk/router";
import { Seg, Text } from "../../sequence/chunk/text";
import { Valued } from "../../sequence/chunk/valued";
import { Values as MarkValues } from "../../sequence/chunk/values";
import type { Kind } from "../../sequence/schema";
import { Parts } from "./parts";
import type { Reads } from "./store";
import type { Named, Paged, Parted } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Paged}: a chunk is written again past 4 KB (build2.md §5), or past its run bound. */
export const BOUND: Bound = { bytes: 4096, chars: 4096, runs: Fold.RUNS };

/** What a container's document holds: a chunk, a list's or tree's index chunk, or a chunk its
 * directory shelves, a keyed container's entry chunk or a rich text's value chunk. */
export type Payload = "chunk" | "ids" | "slots";

const listed = (content: Content): boolean => content === "list" || content === "tree";

/** A container's first state when it holds nothing: one empty chunk of incarnation 1 under a
 * router, a list's or tree's empty index chunk, or a keyed container's empty entry chunk. */
interface Empty {
  readonly router: Router;
  readonly index: Index;
  readonly directory: Directory;
  readonly chunk?: Chunk;
  readonly ids?: Ids;
  readonly slots?: Slots;
  readonly valued?: Valued;
  readonly values?: MarkValues;
}

export class Container {
  readonly content: Content;
  readonly #chunks = new Map<Inc, Chunk>();
  readonly #ids = new Map<Inc, Ids>();
  readonly #slots = new Map<Inc, Slots>();
  readonly #values = new Map<Inc, MarkValues>();
  /** Each document's bytes as stored: a fold reads and writes the decoded documents themselves,
   * so none is held twice decoded. */
  readonly #stored = new Map<Inc, Uint8Array>();
  /** Documents read, for the counted gates. */
  reads = 0;
  /** The documents a fold asked {@link reader} for that this reader had not read: the field reads
   * them and runs the fold's record again. */
  readonly missing = new Map<Inc, Payload>();
  /** {@link Named} */
  #named: ReadonlyMap<Inc, string> | undefined;

  constructor(
    readonly kind: Kind,
    public router: Router,
    public index: Index,
    public directory: Directory,
    public valued: Valued,
    private readonly field: string,
    private readonly store: Reads,
    /** The chunk the container's head holds inline, its router's first, and its bytes. */
    head?: { chunk: Chunk; bytes: Uint8Array },
  ) {
    this.content = Fold.content(kind);
    if (head === undefined) return;
    this.#chunks.set(head.chunk.inc, head.chunk);
    this.#stored.set(head.chunk.inc, head.bytes);
  }

  /** A container as its field's control stores it: its router, the directory beside it, and the
   * chunk the root holds inline; a nested container holds none. */
  static read(
    this: void,
    kind: Kind,
    router: Uint8Array,
    directory: Uint8Array | undefined,
    head: Uint8Array | undefined,
    field: string,
    store: Reads,
    nested: boolean,
  ): Container {
    const routed = Router.read(new Reader(router));
    const content = Fold.content(kind);
    const shelves = directory === undefined ? undefined : new Reader(directory);
    const index = listed(content) && shelves !== undefined ? Index.read(shelves) : new Index();
    const keyed =
      content === "keyed" && shelves !== undefined ? Directory.read(shelves) : new Directory();
    const valued =
      content === "marks" && shelves !== undefined ? Valued.read(shelves) : new Valued();
    shelves?.finish();
    const first = routed.first;
    const chunk =
      first === undefined || head === undefined
        ? undefined
        : {
            chunk: listed(content) ? Chunk.decodeList(head, first) : Chunk.decode(head, first),
            bytes: head,
          };
    const read = new Container(kind, routed, index, keyed, valued, field, store, chunk);
    if (nested) read.#named = new Map();
    return read;
  }

  /** The first state of a container of `kind` that holds nothing, its documents numbered past
   * `next`. */
  static empty(this: void, kind: Kind, next: Next): Empty {
    const content = Fold.content(kind);
    next.inc += 1;
    const number = next.inc;
    if (content === "keyed")
      return {
        router: new Router([]),
        index: new Index(),
        directory: Directory.empty(number),
        slots: new Slots(number),
      };
    const router = new Router([{ inc: number, version: 0, chars: 0 }]);
    if (content === "marks") {
      next.inc += 1;
      return {
        router,
        index: new Index(),
        directory: new Directory(),
        chunk: new Chunk(number, new Text()),
        valued: Valued.empty(next.inc),
        values: new MarkValues(next.inc),
      };
    }
    if (!listed(content))
      return {
        router,
        index: new Index(),
        directory: new Directory(),
        chunk: new Chunk(number, new Text()),
      };
    const [index, made] = List.index([], BOUND, next, 0, new ItemId(Author.deployment(0), 0));
    const [ids] = made;
    return {
      router,
      index,
      directory: new Directory(),
      chunk: Chunk.list(number, new Text(), []),
      ...(ids === undefined ? {} : { ids }),
    };
  }

  /** The bytes a control holds beside a container's router: a list's or tree's index, a keyed
   * container's directory, a rich text's value directory, none for a text. */
  static shelved(
    this: void,
    content: Content,
    index: Index,
    directory: Directory,
    valued: Valued,
  ): Uint8Array | undefined {
    if (content === "text") return undefined;
    const out = new Bytes();
    if (content === "keyed") directory.write(out);
    else if (content === "marks") valued.write(out);
    else index.write(out);
    return out.finish();
  }

  get shelves(): Uint8Array | undefined {
    return Container.shelved(this.content, this.index, this.directory, this.valued);
  }

  routed(): Uint8Array {
    const out = new Bytes();
    this.router.write(out);
    return out.finish();
  }

  /** The documents a fold of this container reads: the ones this reader holds, which the fold
   * moves in place; one it does not hold is {@link missing}. */
  get reader(): Required<Chunks> {
    return {
      read: (inc) => this.#reached(this.#chunks, inc, "chunk"),
      ids: (number) => this.#reached(this.#ids, number, "ids"),
      slots: (number) => this.#reached(this.#slots, number, "slots"),
      values: (number) => this.#reached(this.#values, number, "slots"),
    };
  }

  #reached<T>(from: Map<Inc, T>, number: Inc, part: Payload): T {
    const held = from.get(number);
    if (held !== undefined) return held;
    this.missing.set(number, part);
    throw new EmbeddedInvariantError(`chunked: ${part} ${number} read before it was loaded`);
  }

  holds(number: Inc, part: Payload): boolean {
    switch (part) {
      case "chunk":
        return this.#chunks.has(number);
      case "ids":
        return this.#ids.has(number);
      case "slots":
        return (this.content === "marks" ? this.#values : this.#slots).has(number);
    }
  }

  /** Reads each document `wanted` names that it does not hold, together. */
  async load(wanted: ReadonlyMap<Inc, Payload>): Promise<void> {
    const unread: [Inc, Payload][] = [];
    for (const [number, part] of wanted) {
      if (this.holds(number, part)) continue;
      const seeded = this.seeded(number, part);
      if (seeded !== undefined) this.hold(number, part, seeded);
      else if (this.unnamed(number, part)) throw Container.UNNAMED();
      else unread.push([number, part]);
    }
    const docs = await this.store.parts(
      this.field,
      unread.map(([number]) => number),
    );
    for (const [at, [number, part]] of unread.entries()) {
      const parts = docs[at];
      if (parts === undefined || parts.length === 0)
        throw new EmbeddedInvariantError(`chunked: the container names ${part} ${number} unstored`);
      this.hold(number, part, Parts.decode(parts));
    }
  }

  /** {@link Named} */
  unnamed(number: Inc, part: Payload): boolean {
    return (
      this.#named === undefined &&
      part === "chunk" &&
      this.content === "text" &&
      this.router.entries.some((entry) => entry.inc === number && entry.version === 0)
    );
  }

  /** {@link Named} */
  static UNNAMED(this: void): ConvexError<{ embeddedUnnamed: true }> {
    return new ConvexError({ embeddedUnnamed: true });
  }

  /** {@link Named} */
  static unnamedError(this: void, error: unknown): boolean {
    return error instanceof ConvexError && recordOf(error.data)?.embeddedUnnamed === true;
  }

  /** {@link Named} */
  name(text: string): void {
    if (this.content !== "text") return;
    const named = new Map<Inc, string>();
    let unit = 0;
    for (const entry of this.router.entries) {
      let end = unit;
      for (let n = 0; n < entry.chars && end < text.length; n++) {
        const code = text.charCodeAt(end);
        end += code >= 0xd800 && code <= 0xdbff && end + 1 < text.length ? 2 : 1;
      }
      if (entry.version === 0) named.set(entry.inc, text.slice(unit, end));
      unit = end;
    }
    this.#named = named;
  }

  /** {@link Named} */
  seeded(number: Inc, part: Payload): Uint8Array | undefined {
    const text = part === "chunk" ? this.#named?.get(number) : undefined;
    if (text !== undefined) {
      const segs = text.length === 0 ? [] : [Seg.of([{ kind: "inc", inc: number }], 0, text)];
      return new Chunk(number, new Text(segs)).encode();
    }
    if (this.content === "text" && this.#named === undefined) return undefined;
    if (!this.#first(number, part)) return undefined;
    if (part === "chunk")
      return listed(this.content)
        ? Chunk.list(number, new Text(), []).encode()
        : new Chunk(number, new Text()).encode();
    if (part === "ids") return new Ids(number, []).encode();
    return this.content === "marks" ? new MarkValues(number).encode() : new Slots(number).encode();
  }

  /** {@link Named} */
  #first(number: Inc, part: Payload): boolean {
    const shelves =
      part === "chunk"
        ? this.router.entries.map((entry) => ({ number: entry.inc, version: entry.version }))
        : part === "ids"
          ? this.index.shelves
          : this.content === "marks"
            ? this.valued.shelves
            : this.directory.shelves;
    return shelves.some((shelf) => shelf.number === number && shelf.version === 0);
  }

  /** A document read past the reader's own reads. */
  hold(number: Inc, part: Payload, bytes: Uint8Array): void {
    if (this.holds(number, part)) return;
    this.reads += 1;
    this.#stored.set(number, bytes);
    this.#decode(number, part, bytes);
  }

  /** A held document standing as `bytes` spell it, its bytes as stored kept: what a splice of the
   * row's value reads as the document stood when the field opened. */
  stand(number: Inc, part: Payload, bytes: Uint8Array): void {
    if (!this.holds(number, part))
      throw new EmbeddedInvariantError(`chunked: document ${number} stood before it was read`);
    this.#decode(number, part, bytes);
  }

  /** Each held document whose state is not its bytes as stored, spelled as it stands. */
  moved(): { readonly inc: Inc; readonly holding: Payload; readonly bytes: Uint8Array }[] {
    const out: { inc: Inc; holding: Payload; bytes: Uint8Array }[] = [];
    const each = (number: Inc, holding: Payload, bytes: Uint8Array): void => {
      if (!Container.#same(bytes, this.#stored.get(number)))
        out.push({ inc: number, holding, bytes });
    };
    for (const [number, chunk] of this.#chunks) each(number, "chunk", chunk.encode());
    for (const [number, ids] of this.#ids) each(number, "ids", ids.encode());
    for (const [number, slots] of this.#slots) each(number, "slots", slots.encode());
    for (const [number, values] of this.#values) each(number, "slots", values.encode());
    return out;
  }

  static #same(a: Uint8Array, b: Uint8Array | undefined): boolean {
    if (b === undefined || a.length !== b.length) return false;
    for (let at = 0; at < a.length; at++) if (a[at] !== b[at]) return false;
    return true;
  }

  #decode(number: Inc, part: Payload, bytes: Uint8Array): void {
    if (part === "ids") this.#ids.set(number, Ids.decode(bytes, number));
    else if (part === "slots" && this.content === "marks")
      this.#values.set(number, MarkValues.decode(bytes, number));
    else if (part === "slots") this.#slots.set(number, Slots.decode(bytes, number));
    else
      this.#chunks.set(
        number,
        listed(this.content) ? Chunk.decodeList(bytes, number) : Chunk.decode(bytes, number),
      );
  }

  /** Every document of the container: its chunks, index chunks and entry chunks. */
  async all(): Promise<void> {
    const wanted = new Map<Inc, Payload>();
    for (const entry of this.router.entries) wanted.set(entry.inc, "chunk");
    for (const shelf of this.index.shelves) wanted.set(shelf.number, "ids");
    for (const shelf of this.directory.shelves) wanted.set(shelf.number, "slots");
    for (const shelf of this.valued.shelves) wanted.set(shelf.number, "slots");
    await this.load(wanted);
  }

  /** A document's bytes as stored, read once. */
  async document(number: Inc, holding: Payload): Promise<Uint8Array> {
    await this.load(new Map([[number, holding]]));
    return this.bytes(number);
  }

  /** A held document's bytes as stored, or as the last {@link wrote} wrote them. */
  bytes(number: Inc): Uint8Array {
    return this.#held(this.#stored, number);
  }

  chunk(inc: Inc): Chunk | undefined {
    return this.#chunks.get(inc);
  }

  /** An index chunk this reader read, as a fold holds it now. */
  idsAt(number: Inc): Ids | undefined {
    return this.#ids.get(number);
  }

  /** A keyed chunk this reader read, as a fold holds it now. */
  slotsAt(number: Inc): Slots | undefined {
    return this.#slots.get(number);
  }

  /** Its chunks in router order, every one read. */
  get chunks(): Chunk[] {
    return this.router.entries.map((entry) => this.#held(this.#chunks, entry.inc));
  }

  /** Its index chunks in index order, every one read. */
  get ids(): Ids[] {
    return this.index.shelves.map((shelf) => this.#held(this.#ids, shelf.number));
  }

  /** Its entry chunks in directory order, every one read. */
  get slots(): Slots[] {
    return this.directory.shelves.map((shelf) => this.#held(this.#slots, shelf.number));
  }

  /** The value chunks that hold the ids `chunks` name, in id order: each one it has not read is
   * {@link missing}. */
  named(chunks: readonly Chunk[]): MarkValues[] {
    const numbers = new Set<Inc>();
    for (const chunk of chunks)
      for (const stretch of chunk.marks.stretches) {
        const number = this.valued.find(stretch.id);
        if (number !== undefined) numbers.add(number);
      }
    return this.valued.shelves
      .filter((shelf) => numbers.has(shelf.number))
      .map((shelf) => this.#reached(this.#values, shelf.number, "slots"));
  }

  #held<T>(from: Map<Inc, T>, number: Inc): T {
    const held = from.get(number);
    if (held === undefined)
      throw new EmbeddedInvariantError(`chunked: document ${number} read before it was loaded`);
    return held;
  }

  /** What a fold wrote, held as the container now stands, each document encoded once: the bytes
   * its bound check encoded, `encoded`, kept as they are. */
  wrote(
    chunks: readonly Chunk[],
    ids: readonly Ids[],
    slots: readonly Slots[],
    router: Router,
    index: Index,
    directory: Directory,
    encoded: ReadonlyMap<Inc, Uint8Array>,
    values: readonly MarkValues[] = [],
    valued: Valued = this.valued,
    dropped: readonly Inc[] = [],
  ): void {
    for (const chunk of chunks) {
      this.#chunks.set(chunk.inc, chunk);
      this.#stored.set(chunk.inc, encoded.get(chunk.inc) ?? chunk.encode());
    }
    for (const each of ids) {
      this.#ids.set(each.number, each);
      this.#stored.set(each.number, encoded.get(each.number) ?? each.encode());
    }
    for (const each of slots) {
      this.#slots.set(each.number, each);
      this.#stored.set(each.number, encoded.get(each.number) ?? each.encode());
    }
    for (const each of values) {
      this.#values.set(each.number, each);
      this.#stored.set(each.number, encoded.get(each.number) ?? each.encode());
    }
    for (const number of dropped) {
      this.#values.delete(number);
      this.#stored.delete(number);
    }
    this.router = router;
    this.index = index;
    this.directory = directory;
    this.valued = valued;
  }
}
