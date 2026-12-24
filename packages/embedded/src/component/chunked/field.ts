/** {@link Reseeded} {@link Plain} {@link Composed} */
import { ConvexError, type Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Reader } from "../../lib/reader";
import { DocumentSize } from "../../lib/size";
import { Writer as Bytes } from "../../lib/writer";
import { Chunk } from "../../sequence/chunk/codec";
import {
  type Address,
  type Edited,
  Fold,
  type Folded,
  type Views,
} from "../../sequence/chunk/fold";
import { type Item, ItemId } from "../../sequence/chunk/items";
import { Keyeds } from "../../sequence/chunk/keyed";
import { type Applied as Wrote, Valued } from "../../sequence/chunk/valued";
import { type El, type Inc, Key, OWN, type Run, sameRun } from "../../sequence/chunk/key";
import { Author } from "../../sequence/chunk/author";
import { KeyMap } from "../../sequence/chunk/map";
import { KeyMaps } from "../../sequence/chunk/keymaps";
import { Marks, type Shown } from "../../sequence/chunk/marks";
import type { Op } from "../../sequence/chunk/op";
import type { Rank } from "../../sequence/chunk/rank";
import { Router } from "../../sequence/chunk/router";
import { Transport } from "../../server/transport";
import { type Span, Text } from "../../sequence/chunk/text";
import { textSeg } from "../../sequence/chunk/seg";
import type { Tie } from "../../sequence/chunk/tie";
import { type Kind, emptyValue, fieldKind, unnamedValue } from "../../sequence/schema";
import { Values, equalValues, valueField, valueObject } from "../../sequence/values";
import { Writer } from "../../sequence/writer";
import type { Kept, Moved } from "./applied";
import { Asks, type Asked } from "./asks";
import { Authors } from "./authors";
import { Correction, type Lent, type Sought, type Take } from "./correction";
import { BOUND, Container, type Payload } from "./container";
import { Dictionary } from "./dictionary";
import type { Id } from "../server";
import { Part } from "./part";
import { Parts } from "./parts";
import { type Nested, State } from "./state";
import { type Fields, type Reads, housed, stored } from "./store";
import { writerTie } from "./records";
import { type Hunk, Runs } from "./runs";
import { windows as cuts } from "../../sequence/windows";
import { Snapshot } from "./snapshot";
import { Subtrees } from "./subtrees";
import { FIRST, digest, reseeded } from "./version";
import type { Composed, Plain, Diff } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Assigned, Born, Floor } from "../../../../../docs/spec/fields/merge.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";
import type {
  Adopted,
  Bounded,
  Follow,
  Hold,
  Hosted,
  Intervals,
  Named,
  Parted,
  Raw,
  Reseeded,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Indexed } from "../../../../../docs/spec/sync/peers.yaml";

/** {@link Indexed} */
export const PENDING = 2 ** 30;

export type Tied =
  | { readonly kind: "tied" | "crowded" | "unnamed" }
  | { readonly kind: "untied"; readonly index: number; readonly spelled: Tie; readonly held: Tie };

/** {@link Adopted} */
export interface Adoption {
  readonly writer: Writer;
  readonly index: number;
  readonly digest: string;
  readonly value: Value;
  readonly edits: Edited[];
}

const PLACING: ReadonlySet<Op["kind"]> = new Set(["insert", "put", "nest", "move", "hang"]);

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

const EMPTY = DocumentSize.value("");

/** {@link Bounded} */
const sized = (value: Value): number => DocumentSize.value(value) - EMPTY;

const named = (address: Address): string => address.join("\u0000");

/** {@link Composed} */
const declared = (kind: Kind, address: Address): Kind => {
  let at: Kind | undefined = kind;
  for (const key of address)
    at =
      at === undefined
        ? undefined
        : (at.kind === "list" || at.kind === "tree") && key.startsWith("$")
          ? at.item
          : fieldKind(at, key);
  if (at === undefined) throw new EmbeddedInvariantError("chunked: an address its kind lacks");
  return at;
};

export interface Judged {
  readonly held: boolean;
  /** {@link Bounded} */
  readonly bytes: number;
}

interface Taken {
  readonly item: Item;
  dropped: boolean;
  readonly keys: Set<string>;
}

export type Control = Omit<Fields<"chunkHeads">, "state" | "parts" | "weight">;

export type Stored = Fields<"chunkHeads"> & { readonly _id: Id<"chunkHeads"> };

export interface Place {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
}

export interface Body {
  readonly inc: number;
  readonly holding: Payload;
  readonly chunk: Uint8Array;
}

/** {@link Named}, {@link Reseeded} */
export type Row =
  | { readonly kind: "value"; readonly value: Value; readonly digest?: string }
  | { readonly kind: "digest"; readonly digest: string }
  | { readonly kind: "stored" };

/** {@link Named}, {@link Born} */
export interface First {
  readonly control: Control;
  readonly state: State;
  readonly bodies: readonly Body[];
  readonly named: readonly Body[];
  readonly maps: readonly { readonly inc: Inc; readonly map: Uint8Array }[];
}

/** {@link Composed} */
/** {@link Intervals} */
interface Window {
  readonly entries: readonly { readonly inc: Inc; readonly at: number }[];
  readonly past: number;
  readonly hunks: readonly Hunk[];
}

/** {@link Follow} */
interface Ran {
  readonly ops: readonly Edited[];
  readonly whole: boolean;
  readonly floored: boolean;
}

export interface Written {
  readonly address: Address;
  readonly folded: Folded;
  readonly applied: Wrote;
  readonly container: Container;
}

export class Field {
  readonly #maps = new KeyMaps();
  readonly #mapped = new Set<string>();
  readonly #parts = new Map<string, Part>();
  /** {@link Composed} */
  readonly #named = new Set<string>();
  /** {@link Composed} */
  #gone: Part[] = [];
  readonly #root: Part;
  #adopted = false;
  readonly #ties = new Map<number, Tie | undefined>();
  /** {@link Reseeded} */
  #first: First | undefined;
  #chain: Adoption[] = [];
  #applied: Ran = { ops: [], whole: false, floored: false };
  #reached: string | undefined;
  #digested: { readonly value: Value; readonly digest: string } | undefined;
  /** {@link Raw} */
  #raw: boolean;
  inlined: Inc | undefined;
  next: number;
  bytes: number;

  private constructor(
    readonly control: Control,
    state: State,
    readonly kind: Kind,
    private readonly store: Reads,
  ) {
    const nested = new Map(state.nested.map((each) => [named(each.address), each] as const));
    for (const address of Fold.addresses(kind)) {
      const at = declared(kind, address);
      const held = nested.get(named(address));
      const container =
        address.length === 0
          ? Container.read(
              at,
              state.router,
              state.directory,
              state.head,
              control.field,
              store,
              false,
            )
          : held === undefined
            ? undefined
            : Container.read(
                at,
                held.router,
                held.directory,
                undefined,
                control.field,
                store,
                true,
              );
      if (container === undefined)
        throw new EmbeddedInvariantError("chunked: a nested container its control lacks");
      this.#parts.set(named(address), new Part(address, container, this.#maps));
    }
    for (const held of state.nested) {
      const address = housed(held.address);
      if (address === undefined) continue;
      const container = Container.read(
        declared(kind, address),
        held.router,
        held.directory,
        undefined,
        control.field,
        store,
        true,
        address,
      );
      this.#parts.set(named(address), new Part(address, container, new KeyMaps()));
    }
    this.#root = this.#part([]);
    this.inlined = state.head === undefined ? undefined : this.router.first;
    this.bytes = control.bytes;
    this.next = control.next;
    this.#raw = control.raw === true;
  }

  /** {@link Composed} */
  #part(address: Address): Part {
    const part = this.#parts.get(named(address));
    if (part !== undefined) return part;
    const item = housed(address);
    if (item === undefined) throw new EmbeddedInvariantError("chunked: an address its field lacks");
    const made = new Part(
      item,
      Container.item(declared(this.kind, item), this.field, this.store, item),
      new KeyMaps(),
    );
    this.#parts.set(named(item), made);
    return made;
  }

  /** {@link Composed} */
  #at(edited: Edited, own: number): Part {
    const address = Fold.named(edited.address, [own]) ?? edited.address;
    if (housed(address) !== undefined) this.#named.add(named(address));
    return this.#part(address);
  }

  /** {@link Composed} */
  get #composed(): boolean {
    return Fold.addresses(this.kind).some((address) => {
      const at = Fold.at(this.kind, address);
      return (at.kind === "list" || at.kind === "tree") && Fold.contained(at.item).length > 0;
    });
  }

  get parts(): Part[] {
    return [...this.#parts.values()];
  }

  get router(): Router {
    return this.#root.container.router;
  }

  /** {@link Floor} */
  get retired(): number | undefined {
    return this.router.entries.reduce<number | undefined>(
      (at, { inc }) => (at === undefined || inc < at ? inc : at),
      this.control.mapped?.least,
    );
  }

  /** {@link Parted} */
  get state(): State {
    const [root, ...nested] = this.parts;
    if (root === undefined) throw new EmbeddedInvariantError("chunked: a field with no root");
    const container = root.container;
    const first = container.router.first;
    const head =
      first === undefined || !container.holds(first, "chunk") ? undefined : container.bytes(first);
    const shelved = nested.map((part) => {
      const shelves = part.container.shelves;
      return {
        address: [...part.address],
        router: part.container.routed(),
        ...(shelves === undefined ? {} : { directory: shelves }),
      };
    });
    const state = new State(container.routed(), container.shelves, head, shelved);
    if (head === undefined || state.encode().length <= LIMITS.documentBytes / 2) return state;
    return new State(state.router, state.directory, undefined, shelved);
  }

  get text(): boolean {
    return this.kind.kind === "text";
  }

  get reads(): number {
    let reads = 0;
    for (const part of this.#parts.values()) reads += part.container.reads;
    return reads;
  }

  /** {@link Parted} {@link Reseeded} */
  static async open(
    store: Reads,
    field: string,
    kind: Kind,
    row: Row,
    read?: Stored | null,
  ): Promise<Field | undefined> {
    const control = read === undefined ? await store.head(field) : read;
    if (control === null) return undefined;
    if (row.kind === "value") {
      const held = row.digest ?? digest(row.value);
      if (held !== control.digest) {
        const first = Field.first(control, kind, row.value, held, control);
        const reseeded = Field.seeded(store, first, kind, row.value);
        await reseeded.adopted(row.value);
        return reseeded;
      }
    }
    const [rest = []] = control.parts === undefined ? [] : await store.parts(field, [0]);
    if (rest.length !== (control.parts ?? 0))
      throw new EmbeddedInvariantError("chunked: a control's state parts unstored");
    const state = State.decode(Parts.decode([{ chunk: control.state }, ...rest]));
    const opened = new Field(control, state, kind, store);
    if (row.kind === "value") opened.digest(row.value, row.digest);
    return opened;
  }

  /** {@link Born} */
  static seed(
    this: void,
    value: string,
    next: { inc: Inc },
  ): { router: Router; chunks: readonly Chunk[]; maps: readonly KeyMap[] } {
    const inc = next.inc + 1;
    next.inc = inc;
    const segs = value.length === 0 ? [] : [textSeg([{ kind: "inc", inc }], 0, value)];
    let seed: Chunk | undefined = new Chunk(inc, new Text(segs));
    const router = new Router([{ inc, version: 0, chars: seed.text.chars }]);
    const fold = new Fold("text", router, new KeyMaps(), {
      read: (inc) => {
        const read = seed ?? new Chunk(inc, new Text());
        seed = undefined;
        return read;
      },
    });
    fold.chunk(inc);
    const folded = fold.finish(BOUND, next, 0);
    return { router: folded.router, chunks: folded.chunks, maps: folded.maps };
  }

  /** {@link Born}, {@link Reseeded} */
  static first(
    this: void,
    place: Place,
    kind: Kind,
    value: Value,
    seed: string = digest(value),
    from?: Control,
  ): First {
    const version = from === undefined ? FIRST : reseeded(from.version, seed);
    const common = {
      field: place.field,
      table: place.table,
      rowId: place.rowId,
      name: place.name,
      version,
      writers: Math.max(from?.writers ?? 0, Fold.reserve(kind, value)),
      adopted: Math.max(from?.writers ?? 0, Fold.reserve(kind, value)),
      seed,
      ...(from?.row === undefined ? {} : { row: from.row }),
      ...(from?.last === undefined ? {} : { last: from.last }),
      ...(from === undefined ? {} : { seeded: version }),
    };
    const next = { inc: from?.next ?? 0 };
    if (kind.kind === "text") {
      const text = typeof value === "string" ? value : "";
      const { router, chunks, maps } = Field.seed(text, next);
      const head = chunks.find((chunk) => chunk.inc === router.first);
      if (head === undefined)
        throw new EmbeddedInvariantError("chunked: a seed with no head chunk");
      return {
        control: {
          ...common,
          digest: text === value ? seed : digest(text),
          next: next.inc,
          bytes: utf8(text),
        },
        state: new State(Field.router(router), undefined, head.encode(), []),
        bodies: [],
        named: chunks
          .filter((chunk) => chunk !== head)
          .map((chunk) => ({ inc: chunk.inc, holding: "chunk", chunk: chunk.encode() })),
        maps: maps.map((map) => {
          const out = new Bytes();
          map.write(out);
          return { inc: map.inc, map: out.finish() };
        }),
      };
    }
    const bodies: Body[] = [];
    const nested: Nested[] = [];
    let root: State | undefined;
    for (const address of Fold.addresses(kind)) {
      const at = declared(kind, address);
      const empty = Container.empty(at, next);
      const directory = Container.shelved(
        Fold.content(at),
        empty.index,
        empty.directory,
        empty.valued ?? new Valued(),
      );
      if (empty.values !== undefined)
        bodies.push({ inc: empty.values.number, holding: "slots", chunk: empty.values.encode() });
      if (empty.ids !== undefined)
        bodies.push({ inc: empty.ids.number, holding: "ids", chunk: empty.ids.encode() });
      if (empty.slots !== undefined)
        bodies.push({ inc: empty.slots.number, holding: "slots", chunk: empty.slots.encode() });
      const router = Field.router(empty.router);
      if (address.length === 0) {
        root = new State(router, directory, empty.chunk?.encode(), []);
        continue;
      }
      if (empty.chunk !== undefined)
        bodies.push({ inc: empty.chunk.inc, holding: "chunk", chunk: empty.chunk.encode() });
      nested.push({
        address: [...address],
        router,
        ...(directory === undefined ? {} : { directory }),
      });
    }
    if (root === undefined) throw new EmbeddedInvariantError("chunked: a field with no root");
    const nothing = emptyValue(kind) ?? null;
    return {
      control: { ...common, digest: digest(nothing), next: next.inc, bytes: sized(nothing) },
      state: new State(root.router, root.directory, root.head, nested),
      bodies,
      named: [],
      maps: [],
    };
  }

  /** {@link Assigned} {@link Born} */
  static async named(this: void, kind: Kind, value: Value, adopted?: number): Promise<Value> {
    return await new Asks(Field.#naming(kind, value, adopted)).answered();
  }

  /** {@link Hosted} {@link Reseeded} */
  static fresh(this: void, field: string, kind: Kind, value: Value): Value {
    const reads = new Snapshot(Snapshot.born(field, 0n));
    const place = { field, table: "", rowId: "", name: "" };
    const opened = Field.seeded(reads, Field.first(place, kind, value), kind, value);
    new Asks(opened.#adopting(value)).held();
    return new Asks(opened.#splicing(value)).held();
  }

  static *#naming(this: void, kind: Kind, value: Value, adopted?: number): Asked<Value> {
    if (!unnamedValue(kind, value)) return value;
    const place = { field: "", table: "", rowId: "", name: "" };
    const reads = new Snapshot(Snapshot.born("", 0n));
    const first = Field.first(place, kind, value);
    const at =
      adopted === undefined
        ? first
        : { ...first, control: { ...first.control, writers: adopted, adopted } };
    const field = Field.seeded(reads, at, kind, value);
    if ((yield* field.#adopting(value)).length === 0) return value;
    yield* field.#laying();
    return yield* field.#rendering();
  }

  static seeded(this: void, store: Reads, first: First, kind: Kind, value: Value): Field {
    const { control, state } = first;
    const field = new Field(control, state, kind, store);
    field.#first = first;
    field.#digested = { value, digest: control.seed };
    for (const body of [...first.bodies, ...first.named])
      field.#holder(body.inc).hold(body.inc, body.holding, body.chunk);
    return field;
  }

  /** {@link Reseeded} */
  get first(): First | undefined {
    return this.#first;
  }

  /** {@link Born}, {@link Reseeded} */
  async lay(): Promise<void> {
    await new Asks(this.#laying()).answered();
  }

  *#laying(): Asked<void> {
    if (this.#first !== undefined && this.#adopted)
      yield* this.#finishing(this.control.version.counter + 1);
  }

  #holder(inc: Inc): Container {
    for (const part of this.#parts.values()) {
      const container = part.container;
      if (
        container.router.holds(inc) ||
        container.index.shelves.some((shelf) => shelf.number === inc) ||
        container.directory.shelves.some((shelf) => shelf.number === inc) ||
        container.valued.shelves.some((shelf) => shelf.number === inc)
      )
        return container;
    }
    throw new EmbeddedInvariantError(`chunked: document ${inc} no container names`);
  }

  get field(): string {
    return this.control.field;
  }

  async load(inc: Inc): Promise<Chunk> {
    const root = this.#root.container;
    await root.load(new Map([[inc, "chunk"]]));
    const chunk = root.chunk(inc);
    if (chunk === undefined) throw new EmbeddedInvariantError(`chunked: incarnation ${inc} unread`);
    return chunk;
  }

  /** {@link Composed} */
  async #map(part: Part, inc: Inc): Promise<void> {
    await new Asks(this.#mapping(part, inc)).answered();
  }

  /** {@link Composed} */
  *#mapping(part: Part, inc: Inc): Asked<void> {
    const item = part.container.housed;
    const key = `${item === undefined ? "" : named(item)}\u0001${inc}`;
    if (this.#mapped.has(key)) return;
    for (const each of this.#parts.values())
      if (each.container.housed === item && each.container.router.holds(inc)) return;
    this.#mapped.add(key);
    const bytes =
      this.#first === undefined
        ? Asks.map(yield { kind: "map", store: this.store, field: this.field, inc, address: item })
            ?.map
        : item === undefined
          ? this.#first.maps.find((each) => each.inc === inc)?.map
          : undefined;
    if (bytes === undefined) {
      if (
        item === undefined &&
        this.#first === undefined &&
        this.control.mapped?.collected !== undefined &&
        inc <= this.next
      )
        throw new ConvexError({ [Transport.REKEY]: true });
      return;
    }
    const map = KeyMap.read(new Reader(new Uint8Array(bytes)));
    part.maps.insert(map);
    for (const entry of map.entries) yield* this.#mapping(part, entry.inc);
  }

  async need(edits: readonly Edited[], own: number): Promise<void> {
    for (const edited of edits) {
      const part = this.#at(edited, own);
      const wanted = new Map<Inc, Payload>();
      for (const op of edited.ops)
        for (const span of op.spans) {
          await this.#map(part, incOf(span.run));
          for (const piece of part.fold.current(span, [own])) wanted.set(incOf(piece.run), "chunk");
        }
      await this.#read(part, wanted);
    }
  }

  async #loaded<T>(attempt: () => T): Promise<T> {
    return await new Asks(this.#loading(attempt)).answered();
  }

  *#loading<T>(attempt: () => T): Asked<T> {
    for (;;) {
      try {
        return attempt();
      } catch (error) {
        const parts = [...this.#parts.values()].filter((part) => part.container.missing.size > 0);
        if (parts.length === 0) throw error;
        for (const part of parts) {
          const wanted = new Map(part.container.missing);
          part.container.missing.clear();
          yield* this.#reading(part, wanted);
        }
      }
    }
  }

  async #read(part: Part, wanted: ReadonlyMap<Inc, Payload>): Promise<void> {
    await new Asks(this.#reading(part, wanted)).answered();
  }

  *#reading(part: Part, wanted: ReadonlyMap<Inc, Payload>): Asked<void> {
    const container = part.container;
    const unread: [Inc, Payload][] = [];
    for (const [number, holding] of wanted) {
      if (container.holds(number, holding)) continue;
      const seeded = container.seeded(number, holding);
      if (seeded !== undefined) container.hold(number, holding, seeded);
      else if (container.unnamed(number, holding)) throw Container.UNNAMED();
      else unread.push([number, holding]);
    }
    const docs =
      unread.length === 0
        ? []
        : Asks.parts(
            yield {
              kind: "parts",
              store: this.store,
              field: this.field,
              incs: unread.map(([number]) => number),
              address: container.housed,
            },
          );
    const unstored: Inc[] = [];
    for (const [at, [number, holding]] of unread.entries()) {
      const parts = docs[at] ?? [];
      if (parts.length === 0) unstored.push(number);
      else container.hold(number, holding, Parts.decode(parts));
    }
    if (unstored.length > 0)
      throw new EmbeddedInvariantError(`chunked: documents ${unstored.join(", ")} unstored`);
    for (const [number, holding] of wanted)
      if (holding === "ids")
        for (const entry of container.idsAt(number)?.entries ?? [])
          yield* this.#mapping(part, incOf(entry.run));
  }

  async knows(edits: readonly Edited[], own: number): Promise<boolean> {
    for (const edited of edits) {
      const address = Fold.named(edited.address, [own]) ?? edited.address;
      const part =
        housed(address) === undefined ? this.#parts.get(named(address)) : this.#part(address);
      if (part === undefined) return false;
      for (const op of edited.ops)
        for (const span of op.spans) {
          await this.#map(part, incOf(span.run));
          for (const piece of part.fold.current(span, [own]))
            if (!part.container.router.holds(incOf(piece.run))) return false;
        }
    }
    return true;
  }

  async all(): Promise<Chunk[]> {
    return await new Asks(this.#whole()).answered();
  }

  *#whole(): Asked<Chunk[]> {
    for (const part of this.#parts.values()) {
      const container = part.container;
      yield* container.whole();
      if (container.content === "list" || container.content === "tree")
        for (const ids of container.ids)
          for (const entry of ids.entries) yield* this.#mapping(part, incOf(entry.run));
    }
    return this.#root.container.chunks;
  }

  /** {@link Composed} */
  get #views(): Views {
    return {
      view: (address) =>
        this.#parts.get(named(address))?.view ??
        (housed(address) === undefined ? this.#part(address).view : Fold.empty()),
    };
  }

  async render(): Promise<Value> {
    return await new Asks(this.#rendering()).answered();
  }

  *#rendering(): Asked<Value> {
    yield* this.#whole();
    return Fold.render(this.kind, this.#views);
  }

  async spliced(opened: Value): Promise<Value> {
    return await new Asks(this.#splicing(opened)).answered();
  }

  *#splicing(opened: Value): Asked<Value> {
    if (this.#raw) return opened;
    if (this.#adopted) return yield* this.#loading(() => Fold.render(this.kind, this.#views));
    if (this.#composed) return yield* this.#rendering();
    const value = yield* Field.#naming(this.kind, opened, this.control.adopted);
    const wholes = new Set<string>();
    for (;;) {
      const rendered = yield* this.#loading(() => {
        this.#presence();
        const each = new Map<string, Value>();
        for (const part of this.#parts.values()) {
          const name = named(part.address);
          const kind = part.container.kind;
          const held = wholes.has(name)
            ? Fold.value(kind, part.view)
            : part.spliced(Fold.reached(value, part.address) ?? emptyValue(kind) ?? null);
          if (held === undefined) return { whole: part };
          each.set(name, held);
        }
        return { value: Fold.placed(this.kind, (address) => each.get(named(address)) ?? null) };
      });
      const { whole } = rendered;
      if (whole === undefined) return rendered.value;
      const container = whole.container;
      wholes.add(named(whole.address));
      const wanted = new Map<Inc, Payload>();
      for (const entry of container.router.entries) wanted.set(entry.inc, "chunk");
      for (const shelf of container.index.shelves) wanted.set(shelf.number, "ids");
      yield* this.#reading(whole, wanted);
    }
  }

  #presence(): void {
    const root = this.#root;
    if (root.container.content !== "keyed") return;
    for (const address of Fold.addresses(this.kind).slice(1))
      for (let depth = 1; depth <= address.length; depth++) {
        const number = root.fold.directory.find(Keyeds.name(address.slice(0, depth)));
        if (!root.container.holds(number, "slots")) root.container.reader.slots(number);
      }
  }

  async present(): Promise<void> {
    await this.#loaded(() => this.#presence());
  }

  /** {@link Born} */
  diff(
    written: Value,
    author: Author,
    tie: Tie,
    counter: { next: number },
    kept = false,
  ): Edited[] {
    return new Correction(this.kind, author, tie, kept).written(this.#views, written, counter);
  }

  /** {@link Raw} */
  get raw(): boolean {
    return this.#raw;
  }

  /** {@link Born} */
  get chain(): readonly Adoption[] {
    return this.#chain;
  }

  /** {@link Born} {@link Indexed} {@link Raw} */
  *#deriving(
    value: Value,
    held: string,
    own: number,
  ): Asked<{ readonly writer: Writer; readonly edits: Edited[] } | undefined> {
    const authors = new Authors(this.field);
    for (let again = 0; ; again++) {
      const writer = authors.adopt(this.control.version, held, again);
      const edits = this.#taken(value, own, writer.tie);
      if (edits === undefined) return undefined;
      if (!(yield* this.#loading(() => this.#collides(edits, own, writer.tie))))
        return { writer, edits };
    }
  }

  /** {@link Raw} {@link Born} */
  #taken(value: Value, own: number, tie: Tie): Edited[] | undefined {
    const first = this.#first !== undefined && this.#chain.length === 0;
    try {
      return this.diff(value, Author.device(own), tie, { next: 0 }, first);
    } catch (error) {
      if (error instanceof EmbeddedInvalidArgumentError) return undefined;
      throw error;
    }
  }

  *#keeping(adoption: Adoption): Asked<boolean> {
    this.#ties.set(adoption.index, adoption.writer.tie);
    const refused = yield* this.#loading(() => this.#record(adoption.edits, adoption.index));
    if (refused !== undefined) {
      this.#ties.delete(adoption.index);
      return false;
    }
    this.#chain.push(adoption);
    return true;
  }

  digest(value: Value, known?: string): string {
    if (this.#digested?.value !== value) {
      this.#digested = { value, digest: known ?? digest(value) };
      if (this.#digested.digest === this.control.digest && typeof value === "string")
        this.#root.container.name(value);
    }
    return this.#digested.digest;
  }

  /** {@link Born}, {@link Reseeded}, {@link Raw} */
  async adopted(value: Value, index?: number): Promise<Edited[]> {
    return await new Asks(this.#adopting(value, index)).answered();
  }

  /** {@link Born}, {@link Reseeded}, {@link Raw} */
  *#adopting(value: Value, index?: number): Asked<Edited[]> {
    const held = this.digest(value);
    if ((this.#reached ?? this.control.digest) === held) return [];
    yield* this.#whole();
    this.bytes = sized(value);
    const own = index ?? this.control.writers + this.#chain.length;
    const derived = yield* this.#deriving(value, held, own);
    this.#reached = held;
    const adoption =
      derived === undefined ? undefined : { ...derived, index: own, digest: held, value };
    if (adoption === undefined || !(yield* this.#keeping(adoption))) {
      this.#raw = true;
      return [];
    }
    this.#raw = false;
    this.#adopted = true;
    return adoption.edits;
  }

  #holds(text: Text, router: Router, piece: Span): boolean {
    const index = text.upper(router, Key.char(piece.run, piece.off)) - 1;
    const seg = text.segs[index];
    if (
      seg !== undefined &&
      sameRun(seg.run, piece.run) &&
      piece.off >= seg.off &&
      piece.off < seg.end
    )
      return true;
    const next = text.segs[index + 1];
    return (
      next !== undefined &&
      sameRun(next.run, piece.run) &&
      next.off > piece.off &&
      next.off < piece.off + piece.len
    );
  }

  #covered(text: Text, piece: Span): number {
    let bytes = 0;
    for (const seg of text.segs) {
      const lo = Math.max(seg.off, piece.off);
      const hi = Math.min(seg.end, piece.off + piece.len);
      if (lo < hi && sameRun(seg.run, piece.run))
        bytes += utf8(seg.part(lo - seg.off, hi - seg.off).text);
    }
    return bytes;
  }

  async judge(edits: readonly Edited[], own: number): Promise<Judged> {
    return await this.#loaded(() => this.#judged(edits, own));
  }

  /** {@link Indexed} */
  async tied(edits: readonly Edited[], own: number, tie: Tie): Promise<Tied> {
    const dictionary = new Dictionary(this.store, this.field, this.control);
    for (;;) {
      const unread = new Set<number>();
      const tied = await this.#loaded(() => {
        unread.clear();
        return this.#tied(edits, own, tie, unread);
      });
      if (tied.kind !== "tied" || unread.size === 0) return tied;
      for (const index of unread) {
        const writer = await dictionary.writer(index);
        this.#ties.set(index, writer === undefined ? undefined : writerTie(writer));
      }
    }
  }

  /** {@link Indexed} */
  #tied(edits: readonly Edited[], own: number, tie: Tie, unread: Set<number>): Tied {
    let unnamed = false;
    const tables = new Map<Inc, Map<number, Tie>>();
    for (const edited of edits) {
      const fold = this.#at(edited, own).fold;
      for (const op of edited.ops) {
        const places = PLACING.has(op.kind);
        if (!places && op.kind !== "ahead") continue;
        for (const span of op.spans) {
          const beside = Field.#beside(fold, span, own, tables);
          for (const element of span.run) {
            if (element.kind !== "at" || typeof element.author.who !== "number") continue;
            const index = element.author.who;
            const held =
              index === own
                ? tie
                : (beside.find((ties) => ties.has(index))?.get(index) ?? this.#ties.get(index));
            if (held === undefined) {
              if (this.#ties.has(index)) unnamed = true;
              else unread.add(index);
            } else if (!held.equal(element.tie) || (index !== own && held.equal(tie)))
              return { kind: "untied", index, spelled: element.tie, held };
          }
          if (places && Field.#crowds(beside, own, tie)) return { kind: "crowded" };
        }
      }
    }
    return { kind: unnamed ? "unnamed" : "tied" };
  }

  #collides(edits: readonly Edited[], own: number, tie: Tie): boolean {
    const tables = new Map<Inc, Map<number, Tie>>();
    for (const edited of edits) {
      const fold = this.#at(edited, own).fold;
      for (const op of edited.ops)
        for (const span of op.spans) {
          for (const element of span.run)
            if (
              element.kind === "at" &&
              typeof element.author.who === "number" &&
              element.author.who !== own &&
              element.tie.equal(tie)
            )
              return true;
          if (
            PLACING.has(op.kind) &&
            Field.#crowds(Field.#beside(fold, span, own, tables), own, tie)
          )
            return true;
        }
    }
    return false;
  }

  static #crowds(
    this: void,
    beside: readonly ReadonlyMap<number, Tie>[],
    own: number,
    tie: Tie,
  ): boolean {
    return beside.some((ties) => {
      for (const [index, held] of ties) if (index !== own && held.equal(tie)) return true;
      return false;
    });
  }

  /** {@link Indexed} */
  static #beside(
    this: void,
    fold: Fold,
    span: Span,
    own: number,
    tables: Map<Inc, Map<number, Tie>>,
  ): ReadonlyMap<number, Tie>[] {
    return fold.current(span, [own]).map((piece) => {
      const inc = incOf(piece.run);
      let table = tables.get(inc);
      if (table === undefined) {
        table = Field.#tables(fold.chunk(inc).text);
        tables.set(inc, table);
      }
      return table;
    });
  }

  static #tables(this: void, text: Text): Map<number, Tie> {
    const ties = new Map<number, Tie>();
    for (const seg of text.segs)
      for (const element of seg.run)
        if (element.kind === "at" && typeof element.author.who === "number")
          ties.set(element.author.who, element.tie);
    return ties;
  }

  #judged(edits: readonly Edited[], own: number): Judged {
    let held = false;
    let bytes = this.bytes;
    for (const edited of edits) {
      const part = this.#at(edited, own);
      const fold = part.fold;
      const taken = new Map<string, Taken>();
      for (const op of edited.ops) {
        const places = op.kind === "insert" || op.kind === "put" || op.kind === "nest";
        if (places || (op.kind === "delete" && this.text))
          for (const span of op.spans)
            for (const piece of fold.current(span, [own])) {
              const text = fold.chunk(incOf(piece.run)).text;
              if (places) held ||= this.#holds(text, fold.router, piece);
              else bytes -= this.#covered(text, piece);
            }
        if (op.kind === "drop" || op.kind === "set") Field.#taking(part, op, own, taken);
        bytes += Field.#added(op);
      }
      for (const { item, dropped, keys } of taken.values()) {
        if (dropped) bytes -= sized(item.value);
        else
          for (const key of keys) {
            const was = valueObject(item.value)?.[key];
            if (was !== undefined) bytes -= sized(was);
          }
      }
    }
    return { held, bytes };
  }

  /** {@link Bounded} */
  static #taking(
    this: void,
    part: Part,
    op: Extract<Op, { kind: "drop" | "set" }>,
    own: number,
    taken: Map<string, Taken>,
  ): void {
    const id = op.id.resolved([own]);
    let noted = taken.get(id.name);
    if (noted === undefined) {
      const placed = part.fold.placed(id);
      const item =
        placed === undefined
          ? undefined
          : part.container.reader.read(incOf(placed.key.run)).item(part.fold.router, placed.key);
      if (item === undefined) return;
      noted = { item, dropped: false, keys: new Set() };
      taken.set(id.name, noted);
    }
    if (op.kind === "drop") noted.dropped = true;
    else noted.keys.add(op.key);
  }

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
      case "ahead":
        return 0;
    }
  }

  /** {@link Depth} */
  #record(edits: readonly Edited[], own: number, rank?: Rank): Error | undefined {
    const done: Part[] = [];
    const applied: Edited[] = [];
    let [whole, floored] = [true, false];
    try {
      for (const edited of this.#ordered(edits)) {
        const part = this.#at(edited, own);
        const holder = this.#within(part);
        whole &&= holder === undefined || holder.fold.stands(holder.id);
        this.#dropping(part, edited.ops, own);
        const refused = part.record(edited.ops, own, rank);
        if (refused !== undefined) {
          for (const each of done) each.undo();
          return refused;
        }
        done.push(part);
        applied.push({ address: edited.address, ops: part.applied });
        whole &&= part.whole;
        floored ||= part.floored;
      }
    } catch (error) {
      for (const each of done) each.undo();
      throw error;
    }
    this.#applied = { ops: applied, whole, floored };
    return undefined;
  }

  /** {@link Follow} */
  get applied(): Ran {
    return this.#applied;
  }

  /** {@link Composed} */
  #dropping(part: Part, ops: readonly Op[], own: number): void {
    const kind = part.container.kind;
    if (kind.kind !== "list" && kind.kind !== "tree") return;
    const paths = Fold.contained(kind.item);
    if (paths.length === 0) return;
    for (const each of ops) {
      const op = each.kind === "ahead" ? each.op : each;
      if (op.kind !== "drop") continue;
      const segment = Fold.segment(op.id.resolved([own]));
      for (const path of paths) this.#named.add(named([...part.address, segment, ...path]));
    }
  }

  #ordered(edits: readonly Edited[]): Edited[] {
    const rank = (edited: Edited): number => {
      if (housed(edited.address) !== undefined) return 2;
      const content = this.#part(edited.address).container.content;
      return content === "tree" ? 0 : content === "text" || content === "marks" ? 2 : 1;
    };
    return [...edits].sort((a, b) => rank(a) - rank(b));
  }

  async apply(
    edits: readonly Edited[],
    own: number,
    judged: Judged,
    rank?: Rank,
  ): Promise<Error | undefined> {
    const refused = await this.#loaded(() => this.#record(edits, own, rank));
    if (refused === undefined) this.bytes = judged.bytes;
    return refused;
  }

  /** {@link Composed} */
  async finish(version: number): Promise<Written[]> {
    return await new Asks(this.#finishing(version)).answered();
  }

  /** {@link Composed} */
  *#finishing(version: number): Asked<Written[]> {
    for (const part of this.#parts.values())
      yield* part.container.loading(new Map(part.fold.reached.map((number) => [number, "slots"])));
    const next = { inc: this.next };
    const written: Written[] = [];
    for (const part of this.#parts.values()) {
      const own = part.container.housed === undefined ? next : { inc: part.container.last };
      written.push({
        address: part.address,
        ...part.finish(own, version),
        container: part.container,
      });
    }
    this.next = next.inc;
    yield* this.#loading(() => this.#dropped());
    return written.filter(
      (each) => this.#parts.get(named(each.address))?.container === each.container,
    );
  }

  /** {@link Composed} */
  #within({ address }: Part): { readonly fold: Fold; readonly id: ItemId } | undefined {
    const at = address.findIndex((key) => key.startsWith("$"));
    const id = ItemId.decode(address[at]?.slice(1) ?? "");
    const fold = this.#parts.get(named(address.slice(0, at)))?.fold;
    return id === undefined || fold === undefined ? undefined : { fold, id };
  }

  /** {@link Composed} */
  #dropped(): void {
    for (const name of this.#named) {
      const part = this.#parts.get(name);
      if (part === undefined) continue;
      const holder = this.#within(part);
      if (holder === undefined || holder.fold.placed(holder.id) !== undefined) continue;
      this.#parts.delete(name);
      this.#gone.push(part);
    }
    this.#named.clear();
  }

  /** {@link Composed} */
  gone(): Part[] {
    const gone = this.#gone;
    this.#gone = [];
    return gone;
  }

  async value(old: Value): Promise<Value> {
    const value = await this.spliced(old);
    this.bytes = sized(value);
    return value;
  }

  /** {@link Diff} */
  async correction(
    opened: Value,
    written: Value,
    author: Author,
    tie: Tie,
    counter: { next: number },
  ): Promise<Edited[]> {
    const value = await Field.named(this.kind, opened, this.control.adopted);
    const composed = this.#composed;
    if (composed) await this.all();
    const correction = new Correction(this.kind, author, tie);
    const sought: Sought[] = [];
    const lent: Lent[] = [];
    for (const address of Fold.addresses(this.kind)) {
      const part = this.#part(address);
      const kind = part.container.kind;
      const empty = emptyValue(kind) ?? null;
      const row = address.length === 0 ? value : (Fold.reached(value, address) ?? empty);
      const now = address.length === 0 ? written : (Fold.reached(written, address) ?? empty);
      const [each, shown] = await this.#sought(part, row, now, composed);
      sought.push(each);
      if (composed)
        lent.push(
          ...(await this.#loaded(() =>
            correction.lent(this.#views, kind, address, each.written, shown),
          )),
        );
    }
    return correction.edits(sought, lent, counter, composed);
  }

  /** {@link Diff} */
  async #sought(
    part: Part,
    row: Value,
    now: Value,
    composed: boolean,
  ): Promise<[Sought, shown: Value]> {
    const container = part.container;
    const kind = container.kind;
    const address = part.address;
    const old = await this.#loaded(() =>
      composed
        ? Fold.value(kind, part.view, [address, this.#views])
        : this.#adopted
          ? Fold.value(kind, part.view)
          : part.spliced(row),
    );
    if (old === undefined) throw new EmbeddedInvariantError("chunked: a container unspliced");
    const router = part.fold.router;
    const maps = part.maps;
    const base = { router, maps };
    if (container.content === "keyed") {
      const slots = new Keyeds(kind).held(old);
      const view = { router, maps, chunks: [], ids: [], slots, values: [] };
      return [{ address, written: now, base, takes: [{ kind: "whole", view }] }, old];
    }
    if (container.content === "tree") {
      const subtrees = new Subtrees(old, now);
      const nodes = await this.#loaded(() => subtrees.standing(part.fold));
      const wanted = new Map<Inc, Payload>();
      for (const node of nodes) wanted.set(incOf(node.key.run), "chunk");
      await this.#read(part, wanted);
      return [{ address, written: subtrees.written, base, takes: [{ kind: "stood", nodes }] }, old];
    }
    const listed = container.content === "list";
    if (equalValues(old, now))
      return [{ address, written: listed ? [] : null, base, takes: [] }, old];
    const units = Field.#units(container.content, old, now);
    const runs = new Runs(units.old, units.now, units.same);
    const hunks =
      Array.isArray(old) && Array.isArray(now)
        ? runs.changed(old.map(Field.#keyOf), now.map(Field.#keyOf))
        : typeof old === "string" && typeof now === "string"
          ? cuts(Array.from(old), Array.from(now)).map((window) => ({
              old: [window.from, window.to] as const,
              now: [window.at, window.at + window.len] as const,
            }))
          : [runs.hull];
    const windows: Window[] = [];
    for (const hunk of hunks) {
      const covering = this.#covering(part, Math.max(0, hunk.old[0] - 1), hunk.old[1] + 1);
      const last = windows[windows.length - 1];
      const first = covering.entries[0];
      if (last !== undefined && first !== undefined && first.at <= (last.entries.at(-1)?.at ?? -1))
        windows[windows.length - 1] = {
          entries: [
            ...last.entries,
            ...covering.entries.filter((entry) => entry.at > (last.entries.at(-1)?.at ?? -1)),
          ],
          past: covering.past,
          hunks: [...last.hunks, hunk],
        };
      else windows.push({ entries: covering.entries, past: covering.past, hunks: [hunk] });
    }
    const wanted = new Map<Inc, Payload>();
    for (const window of windows)
      for (const entry of window.entries)
        if (!container.holds(entry.inc, "chunk")) wanted.set(entry.inc, "chunk");
    await this.#read(part, wanted);
    const takes: Take[] = [];
    for (const window of windows) {
      const chunks = window.entries.map((entry) => part.fold.chunk(entry.inc));
      const start = window.entries[0]?.at ?? window.past;
      let end = window.past;
      const last = window.entries[window.entries.length - 1];
      if (last !== undefined) end = last.at + part.fold.chunk(last.inc).text.chars;
      const [first] = window.hunks;
      const final = window.hunks[window.hunks.length - 1];
      if (first === undefined || final === undefined) continue;
      const view = {
        router,
        maps,
        chunks,
        ids: [],
        slots: [],
        values: container.named(chunks),
      };
      const from = start + first.now[0] - first.old[0];
      const to = Math.min(units.now, end + final.now[1] - final.old[1]);
      if (listed) takes.push({ kind: "items", view, from, to });
      else
        takes.push({
          kind: "written",
          view,
          written: units.part(from, to),
          cut:
            typeof now === "string"
              ? window.hunks.map((hunk) => ({
                  from: hunk.old[0] - start,
                  to: hunk.old[1] - start,
                  at: hunk.now[0] - from,
                  len: hunk.now[1] - hunk.now[0],
                }))
              : undefined,
        });
    }
    return [
      {
        address,
        written: listed ? Field.#sparse(old, now, takes, composed) : null,
        base,
        takes,
      },
      old,
    ];
  }

  /** {@link Diff} {@link Composed} */
  static #sparse(old: Value, now: Value, takes: readonly Take[], composed: boolean): Value {
    if (!Array.isArray(old) || !Array.isArray(now)) return now;
    const read = new Set<number>();
    for (const take of takes)
      if (take.kind === "items") for (let at = take.from; at < take.to; at++) read.add(at);
    const held = new Map(composed ? old.map((each) => [valueField(each, "_id"), each]) : []);
    return now.map((each, at) => {
      if (read.has(at)) return each;
      const was = held.get(valueField(each, "_id"));
      return composed && (was === undefined || !equalValues(was, each)) ? each : null;
    });
  }

  /** {@link Intervals} */
  static #keyOf(this: void, value: Value): string {
    const id = valueField(value, "_id");
    return typeof id === "string" ? `$${id}` : Values.encode(value).join(",");
  }

  static #units(
    content: string,
    old: Value,
    now: Value,
  ): {
    old: number;
    now: number;
    same: (at: number, to: number) => boolean;
    part: (from: number, to: number) => Value;
  } {
    if (content === "list") {
      if (!Array.isArray(old) || !Array.isArray(now))
        throw new EmbeddedInvalidArgumentError("a list's value is an array");
      return {
        old: old.length,
        now: now.length,
        same: (at, to) => equalValues(old[at] ?? null, now[to] ?? null),
        part: (from, to) => now.slice(from, to),
      };
    }
    if (content === "text") {
      if (typeof old !== "string" || typeof now !== "string")
        throw new EmbeddedInvalidArgumentError("a text's value is a string");
      const was = Array.from(old);
      const is = Array.from(now);
      return {
        old: was.length,
        now: is.length,
        same: (at, to) => was[at] === is[to],
        part: (from, to) => is.slice(from, to).join(""),
      };
    }
    const [oldText, oldMarks] = Marks.written(old);
    const [nowText, nowMarks] = Marks.written(now);
    const was = Field.#styled(oldText, oldMarks);
    const is = Field.#styled(nowText, nowMarks);
    const chars = Array.from(nowText);
    return {
      old: was.length,
      now: is.length,
      same: (at, to) => was[at] === is[to],
      part: (from, to) => ({
        marks: nowMarks.flatMap((mark) => {
          const lo = Math.max(mark.from, from);
          const hi = Math.min(mark.to, to);
          return lo < hi
            ? [{ from: lo - from, key: mark.key, to: hi - from, value: mark.value }]
            : [];
        }),
        text: chars.slice(from, to).join(""),
      }),
    };
  }

  static #styled(text: string, marks: readonly Shown[]): string[] {
    const chars = Array.from(text);
    const over: string[][] = chars.map(() => []);
    for (const mark of marks) {
      const spelled = `${mark.key}\u0000${Values.encode(mark.value).join(",")}`;
      for (let at = mark.from; at < mark.to; at++) over[at]?.push(spelled);
    }
    return chars.map((char, at) => `${char}\u0001${(over[at] ?? []).sort().join("\u0001")}`);
  }

  #covering(
    part: Part,
    from: number,
    to: number,
  ): { entries: { inc: Inc; at: number }[]; past: number } {
    let at = 0;
    const entries: { inc: Inc; at: number }[] = [];
    for (const entry of part.fold.router.entries) {
      const chars = part.container.holds(entry.inc, "chunk")
        ? part.fold.chunk(entry.inc).text.chars
        : entry.chars;
      const next = at + chars;
      const covers = next > from && at < Math.max(to, from + 1);
      const empty = chars === 0 && at >= from && at <= to;
      if (covers || empty) entries.push({ inc: entry.inc, at });
      at = next;
    }
    return { entries, past: at };
  }

  get adopting(): boolean {
    return this.#adopted;
  }

  /** {@link Hold} */
  get moved(): Moved[] {
    return this.parts.flatMap((part) =>
      part.container.moved().map((doc) => ({
        address: [...part.address],
        holding: doc.holding,
        inc: doc.inc,
        bytes: stored(doc.bytes),
      })),
    );
  }

  /** {@link Hold} */
  async stand(kept: Kept): Promise<void> {
    for (const doc of kept.docs) {
      const part = this.#part(doc.address);
      const container = part.container;
      await this.#read(part, new Map([[doc.inc, doc.holding]]));
      const stored = doc.holding === "chunk" ? container.chunk(doc.inc) : undefined;
      container.stand(doc.inc, doc.holding, new Uint8Array(doc.bytes));
      if (stored !== undefined) part.fold.stand(doc.inc, stored);
      if (doc.holding === "ids")
        for (const entry of container.idsAt(doc.inc)?.entries ?? [])
          await this.#map(part, incOf(entry.run));
    }
    this.bytes = kept.bytes;
  }

  step(op: Op, own: number): void {
    this.#root.fold.step(op, [own]);
  }

  static spell(this: void, edits: readonly Edited[], own: number): Edited[] {
    const author = (held: Author): Author =>
      held.who === own ? new Author(OWN, held.minter) : held;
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
          return { ...op, spans: spans(op.spans) };
        case "keyed":
          return { ...op, item: parent(op.item), spans: spans(op.spans) };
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
        case "ahead": {
          const inner = spelled(op.op);
          return { kind: "ahead", op: inner, spans: inner.spans };
        }
      }
    };
    const address = (held: Address): Address =>
      held.map((key) => {
        const item = key.startsWith("$") ? ItemId.decode(key.slice(1)) : undefined;
        return item === undefined ? key : Fold.segment(id(item));
      });
    return edits.map((edited) => ({
      address: address(edited.address),
      ops: edited.ops.map(spelled),
    }));
  }

  static router(this: void, router: Router): Uint8Array {
    const out = new Bytes();
    router.write(out);
    return out.finish();
  }
}
