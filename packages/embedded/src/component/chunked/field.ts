/**
 * A started field as one reader holds it: its control (the owner chain, its root container's head:
 * router, the directory beside it and the head chunk, build3.md §8, and each nested container's
 * router and directory), its containers ({@link Part}), the re-key maps it read, and the writer
 * dictionary's count. Every reader of a field (the check, a hosted run, the chunk answer, the
 * fold) reads its state through {@link Field.adopted}, `adopt(control version, row value)`: the
 * chunks when the row value's digest is the control's, and otherwise those chunks with
 * `diff(render → value)` applied under a writer derived from both, so every reader in an outside
 * write's window holds the same keys and the field's next fold writes them (build5.md §2.2).
 *
 * A field holds one value of its kind ({@link Plain}), in the containers {@link Nesting} gives it.
 * A text's reader reads only the chunks its ops reach and splices the rest of its value from the
 * row's; a reader of any other kind reads every document of its containers, which its render and
 * its diff walk whole.
 */
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Chunk } from "../../sequence/chunk/codec";
import {
  type Address,
  type Edited,
  Fold,
  type Folded,
  type Views,
} from "../../sequence/chunk/fold";
import { ItemId } from "../../sequence/chunk/items";
import { Author, type El, type Inc, Key, type Run, Runs } from "../../sequence/chunk/key";
import { KeyMap, KeyMaps } from "../../sequence/chunk/map";
import type { Op } from "../../sequence/chunk/op";
import { Router } from "../../sequence/chunk/router";
import { Scalars, Seg, type Span, Text } from "../../sequence/chunk/text";
import { type Kind, Schema } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import type { Writer } from "../../sequence/id";
import type { Doc } from "../server";
import { Authors } from "./authors";
import { Container, type Holding } from "./container";
import { Part } from "./part";
import { type Fields, type Reads, stored } from "./store";
import { UNFOLDED, digest } from "./version";
import type { Nesting, Plain } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";

/** The index a reader gives a writer the field has not indexed yet: past every index a head holds,
 * as `own` sorts (`sequence/chunk/key.ts`, Who), and the same for every reader. */
export const PENDING = 2 ** 30;

/** {@link Depth}: a tree at a document's top key holds 7 levels of nodes. */
const LEVELS = 7;

const incOf = (run: Run): Inc => {
  const first = run[0];
  if (first?.kind !== "inc") throw new EmbeddedInvariantError("chunked: a key with no incarnation");
  return first.inc;
};

const utf8 = (text: string): number => {
  let n = 0;
  for (let at = 0; at < text.length; at++) {
    const unit = text.charCodeAt(at);
    if (unit < 0x80) n += 1;
    else if (unit < 0x800) n += 2;
    else if (unit >= 0xd800 && unit <= 0xdbff) {
      n += 4;
      at += 1;
    } else n += 3;
  }
  return n;
};

/** The bytes a value counts against its row's document bound: a text's UTF-8, any other kind's
 * one encoding. */
const sized = (value: Value): number =>
  typeof value === "string" ? utf8(value) : Values.encode(value).length;

const named = (address: Address): string => address.join("\u0000");

/** The kind declared at `address` under a field of `kind`. */
const declared = (kind: Kind, address: Address): Kind => {
  let at: Kind | undefined = kind;
  for (const key of address) at = at === undefined ? undefined : Schema.field(at, key);
  if (at === undefined) throw new EmbeddedInvariantError("chunked: an address its kind lacks");
  return at;
};

/** What judging a record before it applies found (build4.md §4, build5.md §4.3). */
export interface Judged {
  /** An insert, a put or a node at a key the state holds. */
  readonly held: boolean;
  /** The value's bytes once applied: a text's exactly; any other kind's at most, what its record
   * adds counted and what it takes away left to the render that ends the fold. */
  readonly bytes: number;
}

/** A control as a reader holds it: stored, or an unstarted field's first state in memory. */
export type Control = Fields<"chunkHeads">;

/** Where a field's value renders: its row and field name. */
export interface Place {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
}

/** A document of an unstarted field's containers that its control does not hold inline. */
export interface Body {
  readonly inc: number;
  readonly holding: Holding;
  readonly chunk: Uint8Array;
}

/** An unstarted field's first state: its control, and the documents of its containers that are
 * not its head. */
export interface First {
  readonly control: Control;
  readonly bodies: readonly Body[];
}

/** What a fold of one container wrote, and the container, which holds each document's bytes. */
export interface Written {
  readonly address: Address;
  readonly folded: Folded;
  readonly container: Container;
}

export class Field {
  readonly #maps = new KeyMaps();
  readonly #mapped = new Set<Inc>();
  readonly #parts = new Map<string, Part>();
  readonly #root: Part;
  /** The next number, past every one a re-key or a split made. */
  next: number;
  bytes: number;

  private constructor(
    readonly control: Control,
    readonly kind: Kind,
    private readonly store: Reads,
  ) {
    const nested = new Map(
      (control.nested ?? []).map((each) => [named(each.address), each] as const),
    );
    for (const address of Fold.addresses(kind)) {
      const at = declared(kind, address);
      const held = nested.get(named(address));
      const container =
        address.length === 0
          ? Container.read(
              at,
              new Uint8Array(control.router),
              control.directory === undefined ? undefined : new Uint8Array(control.directory),
              new Uint8Array(control.head),
              control.field,
              store,
            )
          : held === undefined
            ? undefined
            : Container.read(
                at,
                new Uint8Array(held.router),
                held.directory === undefined ? undefined : new Uint8Array(held.directory),
                undefined,
                control.field,
                store,
              );
      if (container === undefined)
        throw new EmbeddedInvariantError("chunked: a nested container its control lacks");
      this.#parts.set(
        named(address),
        new Part(address, container, this.#maps, LEVELS - address.length),
      );
    }
    this.#root = this.#part([]);
    this.bytes = control.bytes;
    this.next = control.next;
  }

  #part(address: Address): Part {
    const part = this.#parts.get(named(address));
    if (part === undefined) throw new EmbeddedInvariantError("chunked: an address its field lacks");
    return part;
  }

  /** Its containers, the root first. */
  get parts(): Part[] {
    return [...this.#parts.values()];
  }

  get router(): Router {
    return this.#root.container.router;
  }

  /** Whether the field is a text, whose readers read only what its ops reach. */
  get text(): boolean {
    return this.kind.kind === "text";
  }

  /** Documents read, for the counted gates. */
  get reads(): number {
    let reads = 0;
    for (const part of this.#parts.values()) reads += part.container.reads;
    return reads;
  }

  /** The field's control and head, or none for an unstarted field. A field of any kind but text
   * reads every document of its containers. */
  static async open(store: Reads, field: string, kind: Kind): Promise<Field | undefined> {
    const control = await store.head(field);
    if (control === null) return undefined;
    const held = new Field(control, kind, store);
    if (!held.text) await held.all();
    return held;
  }

  /** The first state of an unstarted text: its value as one chunk of incarnation 1, the
   * incarnation's own run, a pure function of the value (build4.md §8). */
  static seed(this: void, value: string): { router: Router; chunk: Chunk } {
    const segs = value.length === 0 ? [] : [Seg.of([{ kind: "inc", inc: 1 }], 0, value)];
    const chunk = new Chunk(1, new Text(segs));
    return { router: new Router([{ inc: 1, version: 0, chars: chunk.text.chars }]), chunk };
  }

  /** The first state of an unstarted field: a text's {@link seed}; any other kind's containers
   * holding nothing, which the row's value is then adopted into as an outside write is (build5.md
   * §2.2). Its seed is the row value's digest either way. */
  static first(this: void, place: Place, kind: Kind, value: Value): First {
    const common = {
      field: place.field,
      table: place.table,
      rowId: place.rowId,
      name: place.name,
      version: { counter: 0, nonce: "" },
      writers: 0,
      seed: digest(value),
      cursor: UNFOLDED,
    };
    if (kind.kind === "text") {
      if (typeof value !== "string")
        throw new EmbeddedInvalidArgumentError("a text field's value is a string");
      const { router, chunk } = Field.seed(value);
      return {
        control: {
          ...common,
          digest: digest(value),
          router: stored(Field.router(router)),
          head: stored(chunk.encode()),
          next: 2,
          bytes: utf8(value),
        },
        bodies: [],
      };
    }
    const next = { inc: 0 };
    const bodies: Body[] = [];
    const nested: { address: string[]; router: ArrayBuffer; directory?: ArrayBuffer }[] = [];
    let root: { router: ArrayBuffer; head: ArrayBuffer; directory?: ArrayBuffer } | undefined;
    for (const address of Fold.addresses(kind)) {
      const at = declared(kind, address);
      const empty = Container.empty(at, next);
      const shelves = Container.shelved(Fold.content(at), empty.index, empty.directory);
      const directory = shelves === undefined ? {} : { directory: stored(shelves) };
      if (empty.ids !== undefined)
        bodies.push({ inc: empty.ids.number, holding: "ids", chunk: empty.ids.encode() });
      if (empty.slots !== undefined)
        bodies.push({ inc: empty.slots.number, holding: "slots", chunk: empty.slots.encode() });
      const router = stored(Field.router(empty.router));
      if (address.length === 0) {
        root = { router, head: stored(empty.chunk?.encode() ?? new Uint8Array()), ...directory };
        continue;
      }
      if (empty.chunk !== undefined)
        bodies.push({ inc: empty.chunk.inc, holding: "chunk", chunk: empty.chunk.encode() });
      nested.push({ address: [...address], router, ...directory });
    }
    if (root === undefined) throw new EmbeddedInvariantError("chunked: a field with no root");
    const nothing = Schema.empty(kind) ?? null;
    return {
      control: {
        ...common,
        ...root,
        ...(nested.length === 0 ? {} : { nested }),
        digest: digest(nothing),
        next: next.inc,
        bytes: sized(nothing),
      },
      bodies,
    };
  }

  /** An unstarted field as its first state stands, which a device keys against until a fold
   * starts it. */
  static seeded(this: void, store: Reads, place: Place, kind: Kind, value: Value): Field {
    const { control, bodies } = Field.first(place, kind, value);
    const field = new Field(control, kind, store);
    for (const body of bodies) field.#holder(body.inc).hold(body.inc, body.holding, body.chunk);
    return field;
  }

  /** The container whose router, index or directory names document `inc`. */
  #holder(inc: Inc): Container {
    for (const part of this.#parts.values()) {
      const container = part.container;
      if (
        container.router.holds(inc) ||
        container.index.shelves.some((shelf) => shelf.number === inc) ||
        container.directory.shelves.some((shelf) => shelf.number === inc)
      )
        return container;
    }
    throw new EmbeddedInvariantError(`chunked: document ${inc} no container names`);
  }

  get field(): string {
    return this.control.field;
  }

  /** A chunk of the root container, read once. */
  async load(inc: Inc): Promise<Chunk> {
    const root = this.#root.container;
    await root.load(new Map([[inc, "chunk"]]));
    const chunk = root.chunk(inc);
    if (chunk === undefined) throw new EmbeddedInvariantError(`chunked: incarnation ${inc} unread`);
    return chunk;
  }

  /** The maps a stale incarnation goes through, read once each. */
  async #map(inc: Inc): Promise<void> {
    if (this.#mapped.has(inc)) return;
    for (const part of this.#parts.values()) if (part.container.router.holds(inc)) return;
    this.#mapped.add(inc);
    const doc = await this.store.map(this.field, inc);
    if (doc === null) return;
    const map = KeyMap.read(new Reader(new Uint8Array(doc.map)));
    this.#maps.insert(map);
    for (const entry of map.entries) await this.#map(entry.inc);
  }

  /** Loads what `edits` reach: the maps their stale keys go through and, for a text, the chunks
   * they land in; a field of any other kind holds every document already. */
  async need(edits: readonly Edited[], own: number): Promise<void> {
    for (const edited of edits) {
      const part = this.#part(edited.address);
      for (const op of edited.ops)
        for (const span of op.spans) {
          await this.#map(incOf(span.run));
          if (this.text)
            for (const piece of part.fold.current(span, own)) await this.load(incOf(piece.run));
        }
    }
  }

  /** Whether every chunk `edits` reach is one this state holds: ops keyed against a later state
   * name an incarnation a stale snapshot has not stored yet. */
  async knows(edits: readonly Edited[], own: number): Promise<boolean> {
    for (const edited of edits) {
      const part = this.#parts.get(named(edited.address));
      if (part === undefined) return false;
      for (const op of edited.ops)
        for (const span of op.spans) {
          await this.#map(incOf(span.run));
          for (const piece of part.fold.current(span, own))
            if (!part.container.router.holds(incOf(piece.run))) return false;
        }
    }
    return true;
  }

  /** Every document of every container, and the maps their indexes' keys go through. */
  async all(): Promise<Chunk[]> {
    for (const part of this.#parts.values()) {
      const container = part.container;
      await container.all();
      if (container.content === "list" || container.content === "tree")
        for (const ids of container.ids)
          for (const entry of ids.entries) await this.#map(incOf(entry.run));
    }
    return this.#root.container.chunks;
  }

  /** `S` by address, every document read. */
  get #views(): Views {
    return { view: (address) => this.#part(address).view };
  }

  /** The field's value as `S` stands, rendered from every document. */
  async render(): Promise<Value> {
    await this.all();
    return Fold.render(this.kind, this.#views);
  }

  /** The ops that take `S`, every document read, to `written`, minted under `author`'s
   * `counter`. */
  diff(written: Value, author: Author, counter: { next: number }): Edited[] {
    return Fold.diff(this.kind, this.#views, written, author, counter, LEVELS);
  }

  /** {@link Field.adopted}'s writer, when the value is not the chunks'. */
  adopter(value: Value): Writer | undefined {
    const held = digest(value);
    return held === this.control.digest
      ? undefined
      : new Authors(this.field).adopt(this.control.version, held);
  }

  /** `adopt(control version, row value)`: the ops that take the chunks to `value`, applied, or
   * none when they agree. The adoption's writer takes the next dictionary index, which the fold
   * that writes it gives first. */
  async adopted(value: Value): Promise<Edited[]> {
    if (this.adopter(value) === undefined) return [];
    await this.all();
    const edits = this.diff(value, Author.device(this.control.writers), { next: 0 });
    const refused = this.#record(edits, this.control.writers);
    if (refused !== undefined) throw refused;
    this.bytes = sized(value);
    return edits;
  }

  /** Whether `piece`'s first char, or any char of it a segment after holds, stands already. */
  #holds(text: Text, router: Router, piece: Span): boolean {
    const index = text.upper(router, Key.char(piece.run, piece.off)) - 1;
    const seg = text.segs[index];
    if (
      seg !== undefined &&
      Runs.equal(seg.run, piece.run) &&
      piece.off >= seg.off &&
      piece.off < seg.end
    )
      return true;
    const next = text.segs[index + 1];
    return (
      next !== undefined &&
      Runs.equal(next.run, piece.run) &&
      next.off > piece.off &&
      next.off < piece.off + piece.len
    );
  }

  /** The UTF-8 bytes of the chars of `piece` the state holds. */
  #covered(text: Text, piece: Span): number {
    let bytes = 0;
    for (const seg of text.segs) {
      const lo = Math.max(seg.off, piece.off);
      const hi = Math.min(seg.end, piece.off + piece.len);
      if (lo < hi && Runs.equal(seg.run, piece.run))
        bytes += utf8(seg.part(lo - seg.off, hi - seg.off).text);
    }
    return bytes;
  }

  /** A record's ops judged on the state before they apply: no op is applied. */
  judge(edits: readonly Edited[], own: number): Judged {
    let held = false;
    let bytes = this.bytes;
    for (const edited of edits) {
      const fold = this.#part(edited.address).fold;
      for (const op of edited.ops) {
        const places = op.kind === "insert" || op.kind === "put" || op.kind === "nest";
        if (places || (op.kind === "delete" && this.text))
          for (const span of op.spans)
            for (const piece of fold.current(span, own)) {
              const text = fold.chunk(incOf(piece.run)).text;
              if (places) held ||= this.#holds(text, fold.router, piece);
              else bytes -= this.#covered(text, piece);
            }
        bytes += Field.#added(op);
      }
    }
    return { held, bytes };
  }

  /** The bytes an op adds to the value. */
  static #added(op: Op): number {
    switch (op.kind) {
      case "insert":
        return utf8(op.text);
      case "put":
      case "nest":
        return op.items.reduce((n, item) => n + sized(item.value), 0);
      case "mark":
      case "set":
        return op.value === undefined ? 0 : sized(op.value);
      case "keyed":
        return op.edit.kind === "assign" || op.edit.kind === "add" ? sized(op.edit.value) : 0;
      case "delete":
      case "drop":
      case "move":
      case "hang":
        return 0;
    }
  }

  /** A record applied to every container it reaches, or, when one refuses it (a tree's past its
   * {@link Depth}, an entry past the chunk bound), put back from every one. */
  #record(edits: readonly Edited[], own: number): Error | undefined {
    const done: Part[] = [];
    for (const edited of edits) {
      const part = this.#part(edited.address);
      const refused = part.record(edited.ops, own);
      if (refused !== undefined) {
        for (const each of done) each.undo();
        return refused;
      }
      done.push(part);
    }
    return undefined;
  }

  /** A record's ops applied, its bytes the ones {@link judge} found; a record the fold refuses is
   * put back whole and its refusal answered. */
  apply(edits: readonly Edited[], own: number, judged: Judged): Error | undefined {
    const refused = this.#record(edits, own);
    if (refused === undefined) this.bytes = judged.bytes;
    return refused;
  }

  /** Writes back every document the fold touched in each container, re-keying and splitting past
   * the chunk bound, at `version`. */
  finish(version: number): Written[] {
    const next = { inc: this.next };
    const written: Written[] = [];
    for (const part of this.#parts.values())
      written.push({
        address: part.address,
        folded: part.finish(next, version),
        container: part.container,
      });
    this.next = next.inc;
    return written;
  }

  /** The value as a fold leaves it, its bytes counted again: a text's spliced from `old` (the row's
   * value, which the chunks rendered as the router `before` stood) and the chunks it wrote, so it
   * reads no untouched chunk; any other kind's rendered from its containers as stored. */
  value(old: Value, before: Router, written: ReadonlySet<Inc>): Value {
    const value =
      this.text && typeof old === "string"
        ? this.#splice(old, before, written)
        : Fold.render(this.kind, { view: (address) => this.#part(address).stored });
    this.bytes = sized(value);
    return value;
  }

  #splice(old: string, before: Router, written: ReadonlySet<Inc>): string {
    const at = new Map<Inc, [number, number]>();
    let offset = 0;
    for (const entry of before.entries) {
      at.set(entry.inc, [offset, entry.chars]);
      offset += entry.chars;
    }
    const root = this.#root.container;
    let out = "";
    for (const entry of this.router.entries) {
      const held = at.get(entry.inc);
      if (written.has(entry.inc) || held === undefined) {
        const chunk = root.chunk(entry.inc);
        if (chunk === undefined)
          throw new EmbeddedInvariantError(`chunked: incarnation ${entry.inc} written unheld`);
        out += chunk.text.render();
        continue;
      }
      const [from, chars] = held;
      const a = Scalars.unit(old, from);
      out += old.slice(a, a + Scalars.unit(old.slice(a), chars));
    }
    return out;
  }

  /** `render(S)` with the router unchanged since the field opened: a text's chunks read rendered
   * and every other one sliced from `value`, which the chunks rendered as the control stands; any
   * other kind's rendered whole. */
  spliced(value: Value): Value {
    if (!this.text || typeof value !== "string") return Fold.render(this.kind, this.#views);
    const root = this.#root;
    let out = "";
    let unit = 0;
    for (const entry of this.router.entries) {
      const units = Scalars.unit(value.slice(unit), entry.chars);
      out +=
        root.container.chunk(entry.inc) === undefined
          ? value.slice(unit, unit + units)
          : root.fold.chunk(entry.inc).text.render();
      unit += units;
    }
    return out;
  }

  /** A text's chunks that cover chars `from` to `to` of {@link spliced}'s value, each with the
   * char it starts at, and the char past the last. */
  #covering(from: number, to: number): { entries: { inc: Inc; at: number }[]; past: number } {
    const root = this.#root;
    let at = 0;
    const entries: { inc: Inc; at: number }[] = [];
    for (const entry of this.router.entries) {
      const chars =
        root.container.chunk(entry.inc) === undefined
          ? entry.chars
          : root.fold.chunk(entry.inc).text.chars;
      const next = at + chars;
      const covers = next > from && at < Math.max(to, from + 1);
      const empty = chars === 0 && at >= from && at <= to;
      if (covers || empty) entries.push({ inc: entry.inc, at });
      at = next;
    }
    return { entries, past: at };
  }

  /** A text's chunks covering chars `from` to `to` that this reader has not read. */
  unread(from: number, to: number): Inc[] {
    return this.#covering(from, to)
      .entries.map((entry) => entry.inc)
      .filter((inc) => this.#root.container.chunk(inc) === undefined);
  }

  /** Reads each of `incs` its store holds: the ones it does not hold. */
  async gather(incs: readonly Inc[]): Promise<Inc[]> {
    const out: Inc[] = [];
    for (const inc of incs) {
      const doc = await this.store.body(this.field, inc);
      if (doc === null) out.push(inc);
      else this.hold(doc);
    }
    return out;
  }

  /** A text's chunk read past the reader's own reads, on a snapshot at the control's version. */
  hold(doc: Doc<"chunkBodies">): void {
    this.#root.container.hold(doc.inc, "chunk", new Uint8Array(doc.chunk));
  }

  /** A text's chunks read that cover chars `from` to `to` of {@link spliced}'s value, as `S` holds
   * them, with the chars they start and end at; none when one of them was not read. */
  window(from: number, to: number): { chunks: Chunk[]; start: number; end: number } | undefined {
    const root = this.#root;
    const covering = this.#covering(from, to);
    const chunks: Chunk[] = [];
    let end = covering.past;
    for (const entry of covering.entries) {
      if (root.container.chunk(entry.inc) === undefined) return undefined;
      const chunk = root.fold.chunk(entry.inc);
      chunks.push(chunk);
      end = entry.at + chunk.text.chars;
    }
    const first = covering.entries[0];
    return { chunks, start: first?.at ?? covering.past, end };
  }

  /** A text's ops applied to `S` one by one, as a correction minted on it is. */
  step(op: Op, own: number): void {
    this.#root.fold.step(op, own);
  }

  /** Ops minted on a state that resolved the writer of index `own`, spelled as its row logs
   * them: that writer's keys and ids as `own`, which the fold resolves to its index. */
  static spell(this: void, edits: readonly Edited[], own: number): Edited[] {
    const author = (held: Author): Author =>
      held.who === own ? new Author("own", held.minter) : held;
    const id = (held: ItemId): ItemId => new ItemId(author(held.author), held.counter);
    const parent = (held: ItemId | undefined): ItemId | undefined =>
      held === undefined ? undefined : id(held);
    const run = (held: Run): Run =>
      held.map((element): El =>
        element.kind === "at" ? { ...element, author: author(element.author) } : element,
      );
    const spans = (held: readonly Span[]): Span[] =>
      held.map((span) => ({ ...span, run: run(span.run) }));
    const items = (held: readonly { id: ItemId; value: Value }[]) =>
      held.map((item) => ({ id: id(item.id), value: item.value }));
    const spelled = (op: Op): Op => {
      switch (op.kind) {
        case "insert":
        case "delete":
        case "mark":
        case "keyed":
          return { ...op, spans: spans(op.spans) };
        case "put":
          return { ...op, spans: spans(op.spans), items: items(op.items) };
        case "nest":
          return {
            ...op,
            parent: parent(op.parent),
            spans: spans(op.spans),
            items: items(op.items),
          };
        case "drop":
        case "move":
        case "set":
          return { ...op, id: id(op.id), spans: spans(op.spans) };
        case "hang":
          return { ...op, id: id(op.id), parent: parent(op.parent), spans: spans(op.spans) };
      }
    };
    return edits.map((edited) => ({ address: edited.address, ops: edited.ops.map(spelled) }));
  }

  static router(this: void, router: Router): Uint8Array {
    const out = new Bytes();
    router.write(out);
    return out.finish();
  }
}
