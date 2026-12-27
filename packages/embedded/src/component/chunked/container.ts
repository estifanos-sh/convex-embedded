/** {@link Parted} */
import { ConvexError } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { record as recordOf } from "../../lib/record";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Chunk } from "../../sequence/chunk/codec";
import {
  type Address,
  type Bound,
  type Chunks,
  type Content,
  Fold,
  type Next,
} from "../../sequence/chunk/fold";
import { Directory } from "../../sequence/chunk/directory";
import { type Index, itemEdge, type Keyed, keyEdge } from "../../sequence/chunk/index";
import { Ids } from "../../sequence/chunk/ids";
import { Slots } from "../../sequence/chunk/slots";
import { type Inc } from "../../sequence/chunk/key";
import { Router } from "../../sequence/chunk/router";
import { Text } from "../../sequence/chunk/text";
import { textSeg } from "../../sequence/chunk/seg";
import { Valued } from "../../sequence/chunk/valued";
import { Values as MarkValues } from "../../sequence/chunk/values";
import type { Kind } from "../../sequence/schema";
import { Engine, writeKind } from "../engine";
import { Asks, type Asked } from "./asks";
import { Parts } from "./parts";
import type { Reads } from "./store";
import type { Named, Paged, Parted } from "../../../../../docs/spec/fields/log.yaml";
import type { Born, Floor } from "../../../../../docs/spec/fields/merge.yaml";

/** {@link Paged} */
export const BOUND: Bound = { bytes: 4096, chars: 4096, runs: Fold.RUNS };

export type Payload = "chunk" | "ids" | "slots";

const [ROUTER, CHUNK, IDS, SLOTS, VALUES] = [0, 4, 5, 6, 7] as const;

const listed = (content: Content): boolean => content === "list" || content === "tree";

/** {@link Born} {@link Floor} */
export interface Laid {
  readonly router: Uint8Array;
  readonly shelves: Uint8Array | undefined;
  readonly docs: readonly {
    readonly inc: Inc;
    readonly holding: Payload;
    readonly chunk: Uint8Array;
  }[];
}

export class Container {
  readonly content: Content;
  readonly #chunks = new Map<Inc, Chunk>();
  readonly #ids = new Map<Inc, Ids>();
  readonly #slots = new Map<Inc, Slots>();
  readonly #values = new Map<Inc, MarkValues>();
  readonly #stored = new Map<Inc, Uint8Array>();
  readonly #stood = new Set<Inc>();
  reads = 0;
  readonly missing = new Map<Inc, Payload>();
  /** {@link Named} */
  #named: ReadonlyMap<Inc, string> | undefined;

  constructor(
    readonly kind: Kind,
    public router: Router,
    public index: Index,
    public directory: Keyed,
    public valued: Valued,
    private readonly field: string,
    private readonly store: Reads,
    head?: { chunk: Chunk; bytes: Uint8Array },
    /** docs/spec/fields/kinds.yaml, Composed */
    readonly housed?: Address,
  ) {
    this.content = new Fold(kind).content;
    if (head === undefined) return;
    this.#chunks.set(head.chunk.inc, head.chunk);
    this.#stored.set(head.chunk.inc, head.bytes);
  }

  static read(
    this: void,
    kind: Kind,
    router: Uint8Array,
    directory: Uint8Array | undefined,
    head: Uint8Array | undefined,
    field: string,
    store: Reads,
    nested: boolean,
    housed?: Address,
  ): Container {
    const routed = Router.read(new Reader(router));
    const content = new Fold(kind).content;
    const shelves = directory === undefined ? undefined : new Reader(directory);
    const index =
      listed(content) && shelves !== undefined
        ? Directory.read(shelves, itemEdge)
        : new Directory(itemEdge);
    const keyed =
      content === "keyed" && shelves !== undefined
        ? Directory.read(shelves, keyEdge)
        : new Directory(keyEdge);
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
    const read = new Container(kind, routed, index, keyed, valued, field, store, chunk, housed);
    if (nested) read.#named = new Map();
    return read;
  }

  /** docs/spec/fields/kinds.yaml, Composed */
  static item(
    this: void,
    kind: Kind,
    field: string,
    store: Reads,
    housed: Address,
    laid: Laid,
  ): Container {
    return Container.read(kind, laid.router, laid.shelves, undefined, field, store, true, housed);
  }

  /** {@link Born} {@link Floor} */
  static laid(this: void, kind: Kind, addresses: readonly Address[], next: Next): Laid[] {
    const reader = Engine.laid((out) => {
      writeKind(out, kind);
      out.u32(next.inc);
      for (const size of [BOUND.bytes, BOUND.chars, BOUND.runs]) out.u32(size);
      out.count(addresses.length);
      for (const address of addresses) {
        out.count(address.length);
        for (const key of address) out.str(key);
      }
    });
    const laid = Array.from({ length: reader.count() }, (): Laid => {
      const state = Array.from({ length: reader.count() }, () => {
        const tag = reader.byte();
        return { tag, bytes: reader.bytes().slice() };
      });
      const router = state.find(({ tag }) => tag === ROUTER)?.bytes;
      if (router === undefined) throw new EmbeddedInvariantError("chunked: laid with no router");
      const docs = Array.from({ length: reader.count() }, () => {
        const tag = reader.byte();
        const inc = reader.u32();
        const holding: Payload = tag === CHUNK ? "chunk" : tag === IDS ? "ids" : "slots";
        return { inc, holding, chunk: reader.bytes().slice() };
      });
      return { router, shelves: state.find(({ tag }) => tag !== ROUTER)?.bytes, docs };
    });
    next.inc = reader.u32();
    return laid;
  }

  /** docs/spec/fields/kinds.yaml, Composed */
  get last(): Inc {
    let last = 1;
    for (const entry of this.router.entries) last = Math.max(last, entry.inc);
    for (const shelf of this.index.shelves) last = Math.max(last, shelf.number);
    for (const shelf of this.valued.shelves) last = Math.max(last, shelf.number);
    return last;
  }

  static shelved(
    this: void,
    content: Content,
    index: Index,
    directory: Keyed,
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

  get reader(): Required<Chunks> {
    return {
      stored: (number) => (this.#stood.has(number) ? undefined : this.#stored.get(number)),
      read: (inc) => this.#reached(this.#chunks, inc, "chunk"),
      ids: (number) => this.#reached(this.#ids, number, "ids"),
      slots: (number) => this.#reached(this.#slots, number, "slots"),
      values: (number) => this.#reached(this.#values, number, "slots"),
    };
  }

  #reached<T>(from: Map<Inc, T>, number: Inc, part: Payload): T {
    const seeded = from.has(number) ? undefined : this.seeded(number, part);
    if (seeded !== undefined) this.hold(number, part, seeded);
    const held = from.get(number);
    if (held !== undefined) return held;
    this.missing.set(number, part);
    throw new EmbeddedInvariantError(`chunked: ${part} ${number} read before it was loaded`);
  }

  /** docs/spec/principles.yaml, Cost */
  get holding(): (readonly [tag: number, number: Inc])[] {
    return [
      ...[...this.#chunks.keys()].map((number) => [CHUNK, number] as const),
      ...[...this.#ids.keys()].map((number) => [IDS, number] as const),
      ...[...this.#slots.keys()].map((number) => [SLOTS, number] as const),
      ...[...this.#values.keys()].map((number) => [VALUES, number] as const),
    ];
  }

  get loaded(): boolean {
    return this.#chunks.size > 0;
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

  async load(wanted: ReadonlyMap<Inc, Payload>): Promise<void> {
    await new Asks(this.loading(wanted)).answered();
  }

  *loading(wanted: ReadonlyMap<Inc, Payload>): Asked<void> {
    const unread: [Inc, Payload][] = [];
    for (const [number, part] of wanted) {
      if (this.holds(number, part)) continue;
      const seeded = this.seeded(number, part);
      if (seeded !== undefined) this.hold(number, part, seeded);
      else if (this.unnamed(number, part)) throw Container.UNNAMED();
      else unread.push([number, part]);
    }
    if (unread.length === 0) return;
    const docs = Asks.parts(
      yield {
        kind: "parts",
        store: this.store,
        field: this.field,
        incs: unread.map(([number]) => number),
        address: this.housed,
      },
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
      const segs = text.length === 0 ? [] : [textSeg([{ kind: "inc", inc: number }], 0, text)];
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

  hold(number: Inc, part: Payload, bytes: Uint8Array): void {
    if (this.holds(number, part)) return;
    this.reads += 1;
    this.#stored.set(number, bytes);
    this.#decode(number, part, bytes);
  }

  stand(number: Inc, part: Payload, bytes: Uint8Array): void {
    if (!this.holds(number, part))
      throw new EmbeddedInvariantError(`chunked: document ${number} stood before it was read`);
    this.#stood.add(number);
    this.#decode(number, part, bytes);
  }

  /** {@link Paged} */
  show(
    chunks: readonly Chunk[],
    ids: readonly Ids[],
    slots: readonly Slots[],
    values: readonly MarkValues[],
  ): void {
    for (const chunk of chunks) {
      this.#stood.add(chunk.inc);
      this.#chunks.set(chunk.inc, chunk);
    }
    for (const each of ids) {
      this.#stood.add(each.number);
      this.#ids.set(each.number, each);
    }
    for (const each of slots) {
      this.#stood.add(each.number);
      this.#slots.set(each.number, each);
    }
    for (const each of values) {
      this.#stood.add(each.number);
      this.#values.set(each.number, each);
    }
  }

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

  *whole(): Asked<void> {
    const wanted = new Map<Inc, Payload>();
    for (const entry of this.router.entries) wanted.set(entry.inc, "chunk");
    for (const shelf of this.index.shelves) wanted.set(shelf.number, "ids");
    for (const shelf of this.directory.shelves) wanted.set(shelf.number, "slots");
    for (const shelf of this.valued.shelves) wanted.set(shelf.number, "slots");
    yield* this.loading(wanted);
  }

  async document(number: Inc, holding: Payload): Promise<Uint8Array> {
    await this.load(new Map([[number, holding]]));
    return this.bytes(number);
  }

  bytes(number: Inc): Uint8Array {
    return this.#held(this.#stored, number);
  }

  chunk(inc: Inc): Chunk | undefined {
    return this.#chunks.get(inc);
  }

  idsAt(number: Inc): Ids | undefined {
    return this.#ids.get(number);
  }

  slotsAt(number: Inc): Slots | undefined {
    return this.#slots.get(number);
  }

  get chunks(): Chunk[] {
    return this.router.entries.map((entry) => this.#held(this.#chunks, entry.inc));
  }

  get ids(): Ids[] {
    return this.index.shelves.map((shelf) => this.#held(this.#ids, shelf.number));
  }

  get slots(): Slots[] {
    return this.directory.shelves.map((shelf) => this.#held(this.#slots, shelf.number));
  }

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

  wrote(
    chunks: readonly Chunk[],
    ids: readonly Ids[],
    slots: readonly Slots[],
    router: Router,
    index: Index,
    directory: Keyed,
    encoded: ReadonlyMap<Inc, Uint8Array>,
    values: readonly MarkValues[] = [],
    valued: Valued = this.valued,
    dropped: readonly Inc[] = [],
  ): void {
    this.#stood.clear();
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
