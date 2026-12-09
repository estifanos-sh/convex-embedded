/**
 * A started field as one reader holds it: its control (the owner chain, its root container's head:
 * router, the directory beside it and the head chunk, build3.md §8, and each nested container's
 * router and directory), its containers ({@link Part}), the re-key maps it read, and the writer
 * dictionary's count. Every reader of a field (the check, a hosted run, the chunk answer, the
 * fold) reads its state through {@link Field.adopted}, `adopt(control version, row value)`: the
 * chunks with the window's logged adoptions applied, and where the row value's digest is not the
 * last of them, `diff(render → value)` applied under a writer derived from both, so every reader
 * in an outside write's window holds the same keys and the field's next fold writes them
 * (build5.md §2.2).
 *
 * A field holds one value of its kind ({@link Plain}), in the containers {@link Composed} gives it.
 * A reader of any kind reads only the documents its ops reach (a record stopped at one it has not
 * read is put back, the document read, and folded again) and splices the rest of its value from
 * the row's ({@link Part.spliced}). An outside write's adoption reads every document.
 */
import type { Value } from "convex/values";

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
import { Tree } from "../../sequence/chunk/tree";
import { type Applied as Wrote, Valued } from "../../sequence/chunk/valued";
import { Author, type El, type Inc, Key, OWN, type Run, Runs } from "../../sequence/chunk/key";
import { KeyMap, KeyMaps } from "../../sequence/chunk/map";
import { Marks, type Shown } from "../../sequence/chunk/marks";
import type { Op } from "../../sequence/chunk/op";
import type { Rank } from "../../sequence/chunk/rank";
import type { Front } from "../../sequence/chunk/slots";
import { Router } from "../../sequence/chunk/router";
import { Seg, type Span, Text } from "../../sequence/chunk/text";
import type { Tie } from "../../sequence/chunk/tie";
import { type Kind, Schema } from "../../sequence/schema";
import { Values } from "../../sequence/values";
import { Writer } from "../../sequence/id";
import { Hex } from "../../lib/digest";
import type { Kept, Moved } from "./applied";
import { Authors } from "./authors";
import { BOUND, Container, type Payload } from "./container";
import type { Doc, Id } from "../server";
import { Part } from "./part";
import { Parts } from "./parts";
import { type Nested, State } from "./state";
import { type Fields, type Reads, stored } from "./store";
import { writerTie } from "./records";
import { Snapshot } from "./snapshot";
import { Subtrees } from "./subtrees";
import { FIRST, UNFOLDED, digest } from "./version";
import type { Composed, Plain } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Assigned, Born } from "../../../../../docs/spec/fields/merge.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";
import type {
  Adopted,
  Applied,
  Bounded,
  Parted,
  Raw,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Indexed } from "../../../../../docs/spec/sync/peers.yaml";

/** The index a reader gives a writer the field has not indexed yet: past every index a head holds,
 * as `own` sorts (`sequence/chunk/key.ts`, Who), and the same for every reader. */
export const PENDING = 2 ** 30;

/** What {@link Field.tied} found: every tie its writer's, one not, or an index no writer holds. */
/** What {@link Field.tied} found: `untied` names the index and the tie its place spells beside
 * the one the field derives for it. */
export type Tied =
  | { readonly kind: "tied" | "crowded" | "unnamed" }
  | { readonly kind: "untied"; readonly index: number; readonly spelled: Tie; readonly held: Tie };

/** One adoption of a window's chain ({@link Adopted}): the writer and dictionary index it mints
 * under, the row's value it took the chunks to and its digest, its ops, and whether a view logged
 * it (`chunkAdoptions`), none where this reader derived it from the row's value past the log. */
export interface Adoption {
  readonly writer: Writer;
  readonly index: number;
  readonly digest: string;
  readonly value: Value;
  readonly edits: Edited[];
  readonly logged: boolean;
}

/** The ops whose spans put a key into a chunk. */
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

/** The bytes a value counts against its row's document bound, as Convex measures it, past the
 * empty string the row's rest counts in its place (`server/folds.ts`): a text's UTF-8. */
const sized = (value: Value): number => DocumentSize.value(value) - EMPTY;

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
  /** The value's bytes once applied ({@link Bounded}): a text's exactly; any other kind's at most,
   * what its record adds counted and what its drops and sets take away of the items the state
   * holds taken off, a tree's descendants, a keyed edit's old value and a mark's left to the
   * render that ends the fold. */
  readonly bytes: number;
}

/** An item a record's drops or sets name, as the state holds it before the record. */
interface Taken {
  readonly item: Item;
  dropped: boolean;
  readonly keys: Set<string>;
}

/** A control as a reader holds it, stored or an unstarted field's first state in memory, but its
 * containers' state, which a reader holds decoded. */
export type Control = Omit<Fields<"chunkHeads">, "state" | "parts">;

/** A control document as a transaction holds it: read, or written by its fold. */
export type Stored = Fields<"chunkHeads"> & { readonly _id: Id<"chunkHeads"> };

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
  readonly holding: Payload;
  readonly chunk: Uint8Array;
}

/** An unstarted field's first state: its control and its containers' state, the documents of
 * its containers that are not its head, and the maps of the re-keys its seed's finish made, which
 * a device that seeded from another value follows its keys of incarnation 1 through
 * ({@link Born}). */
export interface First {
  readonly control: Control;
  readonly state: State;
  readonly bodies: readonly Body[];
  readonly maps: readonly { readonly inc: Inc; readonly map: Uint8Array }[];
}

/** What a fold of one container wrote, and the container, which holds each document's bytes. */
export interface Written {
  readonly address: Address;
  readonly folded: Folded;
  /** A rich text's value chunks its finish wrote and emptied. */
  readonly applied: Wrote;
  readonly container: Container;
}

export class Field {
  readonly #maps = new KeyMaps();
  readonly #mapped = new Set<Inc>();
  readonly #parts = new Map<string, Part>();
  readonly #root: Part;
  /** Whether an outside write's adoption moved the chunks, every document then read: the row's
   * value is no longer `render` of the routers the field opened with. */
  #adopted = false;
  /** The tie of each writer index read, by the writer the dictionary gives it; none for an index
   * it gives none. */
  readonly #ties = new Map<number, Tie | undefined>();
  /** The window's adoptions a view logged, by index, those over the control's version alone. */
  #logged: readonly Doc<"chunkAdoptions">[] = [];
  /** Every logged adoption document read, which the fold that consumes them deletes. */
  #logs: readonly Doc<"chunkAdoptions">[] = [];
  /** The adoptions {@link Field.adopted} applied, oldest first, and the digest the last left. */
  #chain: Adoption[] = [];
  #reached: string | undefined;
  /** The last value digested and its digest: a reader seeding a field from its row's value and
   * adopting that value, or a fold rendering the value it was handed, digests it once. */
  #digested: { readonly value: Value; readonly digest: string } | undefined;
  /** {@link Raw}: the row holds a value its kind does not take, adopted whole. */
  #raw: boolean;
  /** The root's chunk its control holds inline as the field opened or a fold last wrote it, none
   * when it holds none. */
  inlined: Inc | undefined;
  /** The next number, past every one a re-key or a split made. */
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
          ? Container.read(at, state.router, state.directory, state.head, control.field, store)
          : held === undefined
            ? undefined
            : Container.read(at, held.router, held.directory, undefined, control.field, store);
      if (container === undefined)
        throw new EmbeddedInvariantError("chunked: a nested container its control lacks");
      this.#parts.set(named(address), new Part(address, container, this.#maps));
    }
    this.#root = this.#part([]);
    this.inlined = state.head === undefined ? undefined : this.router.first;
    this.bytes = control.bytes;
    this.next = control.next;
    this.#raw = control.raw === true;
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

  /** Its containers' state as they stand: the root's router, the directory beside it and the
   * head chunk inline while the whole state fits one part and this reader holds the chunk, none
   * for a keyed root ({@link Parted}), and each nested container's router and directory. */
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

  /** The field's control and its containers' state, its parts at number 0 joined when it has
   * more than one ({@link Parted}), or none for an unstarted field. `read`: the control as the
   * caller's transaction read it, read here when not given; `started` where that transaction
   * started it, so no adoption is logged over it ({@link Adopted}). */
  static async open(
    store: Reads,
    field: string,
    kind: Kind,
    read?: Stored | null,
    started = false,
  ): Promise<Field | undefined> {
    const control = read === undefined ? await store.head(field) : read;
    if (control === null) return undefined;
    const [rest = []] = control.parts === undefined ? [] : await store.parts(field, [0]);
    if (rest.length !== (control.parts ?? 0))
      throw new EmbeddedInvariantError("chunked: a control's state parts unstored");
    const state = State.decode(Parts.decode([{ chunk: control.state }, ...rest]));
    const opened = new Field(control, state, kind, store);
    const logs = started || (control.adopted ?? 0) === 0 ? [] : await store.adoptions(field);
    const logged: Doc<"chunkAdoptions">[] = [];
    for (const doc of logs)
      if (doc.counter === control.version.counter && doc.index === control.writers + logged.length)
        logged.push(doc);
    opened.#logs = logs;
    opened.#logged = logged;
    return opened;
  }

  /** The first state of an unstarted text, born under {@link BOUND} ({@link Born}): its value as
   * one chunk of incarnation 1, the incarnation's own run, cut by the fold's own re-key, a pure
   * function of the value (build4.md §8) that a device seeding the field builds alike. */
  static seed(
    this: void,
    value: string,
  ): { router: Router; chunks: readonly Chunk[]; maps: readonly KeyMap[]; next: number } {
    const segs = value.length === 0 ? [] : [Seg.of([{ kind: "inc", inc: 1 }], 0, value)];
    let seed: Chunk | undefined = new Chunk(1, new Text(segs));
    const router = new Router([{ inc: 1, version: 0, chars: seed.text.chars }]);
    const fold = new Fold("text", router, new KeyMaps(), {
      read: (inc) => {
        const read = seed ?? new Chunk(inc, new Text());
        seed = undefined;
        return read;
      },
    });
    fold.chunk(1);
    const next = { inc: 1 };
    const folded = fold.finish(BOUND, next, 0);
    return { router: folded.router, chunks: folded.chunks, maps: folded.maps, next: next.inc };
  }

  /** The first state of an unstarted field: a text's {@link seed}; any other kind's containers
   * holding nothing, which the row's value is then adopted into as an outside write is (build5.md
   * §2.2), every index an `_id` of it names reserved, so its adoption and every writer after it
   * index past them ({@link Born}). Its seed is the row value's digest either way, `seed` where the
   * caller holds it. */
  static first(
    this: void,
    place: Place,
    kind: Kind,
    value: Value,
    seed: string = digest(value),
  ): First {
    const common = {
      field: place.field,
      table: place.table,
      rowId: place.rowId,
      name: place.name,
      version: FIRST,
      writers: Fold.reserve(kind, value),
      seed,
      cursor: UNFOLDED,
    };
    if (kind.kind === "text") {
      const text = typeof value === "string" ? value : "";
      const { router, chunks, maps, next } = Field.seed(text);
      const head = chunks.find((chunk) => chunk.inc === router.first);
      if (head === undefined)
        throw new EmbeddedInvariantError("chunked: a seed with no head chunk");
      return {
        control: {
          ...common,
          digest: text === value ? seed : digest(text),
          next,
          bytes: utf8(text),
        },
        state: new State(Field.router(router), undefined, head.encode(), []),
        bodies: chunks
          .filter((chunk) => chunk !== head)
          .map((chunk) => ({ inc: chunk.inc, holding: "chunk", chunk: chunk.encode() })),
        maps: maps.map((map) => {
          const out = new Bytes();
          map.write(out);
          return { inc: map.inc, map: out.finish() };
        }),
      };
    }
    const next = { inc: 0 };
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
    const nothing = Schema.empty(kind) ?? null;
    return {
      control: { ...common, digest: digest(nothing), next: next.inc, bytes: sized(nothing) },
      state: new State(root.router, root.directory, root.head, nested),
      bodies,
      maps: [],
    };
  }

  /** {@link Assigned}: `value` as its first state renders it ({@link Born}), each list item and
   * tree node it holds without an `_id` named by the one that state gives it and each parent by
   * that `_id`: what a row inserted holding `value` holds. A value naming every item stands. */
  static async named(this: void, kind: Kind, value: Value): Promise<Value> {
    if (!Schema.unnamed(kind, value)) return value;
    const place = { field: "", table: "", rowId: "", name: "" };
    const reads = new Snapshot(Snapshot.born("", "", 0n));
    const field = Field.seeded(reads, Field.first(place, kind, value), kind, value);
    if ((await field.adopted(value)).length === 0) return value;
    await field.finish(field.control.version.counter + 1);
    return await field.render();
  }

  /** An unstarted field as its first state `first` stands, which a device keys against until a
   * fold starts it, and that fold starts it from, holding its documents unread. */
  static seeded(this: void, store: Reads, first: First, kind: Kind, value: Value): Field {
    const { control, state, bodies } = first;
    const field = new Field(control, state, kind, store);
    field.#digested = { value, digest: control.seed };
    for (const body of bodies) field.#holder(body.inc).hold(body.inc, body.holding, body.chunk);
    return field;
  }

  /** The container whose router, index, directory or value directory names document `inc`. */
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

  /** Loads what `edits`' keys reach: the maps their stale keys go through and the chunks they
   * land in. What an op reaches through an id or a name its fold reads ({@link Field.#loaded}). */
  async need(edits: readonly Edited[], own: number): Promise<void> {
    for (const edited of edits) {
      const part = this.#part(edited.address);
      const wanted = new Map<Inc, Payload>();
      for (const op of edited.ops)
        for (const span of op.spans) {
          await this.#map(incOf(span.run));
          for (const piece of part.fold.current(span, [own])) wanted.set(incOf(piece.run), "chunk");
        }
      await this.#read(part.container, wanted);
    }
  }

  /** `attempt` run again until it stops at no document a container had not read, each one it
   * stopped at read (and the maps an index chunk's entries go through) between. */
  async #loaded<T>(attempt: () => T): Promise<T> {
    for (;;) {
      try {
        return attempt();
      } catch (error) {
        const parts = [...this.#parts.values()].filter((part) => part.container.missing.size > 0);
        if (parts.length === 0) throw error;
        for (const part of parts) {
          const wanted = new Map(part.container.missing);
          part.container.missing.clear();
          await this.#read(part.container, wanted);
        }
      }
    }
  }

  /** Each document `wanted` names that `container` has not read, read together, and the maps the
   * entries of each index chunk among them go through. */
  async #read(container: Container, wanted: ReadonlyMap<Inc, Payload>): Promise<void> {
    const unread = [...wanted].filter(([number, holding]) => !container.holds(number, holding));
    const docs = await this.store.parts(
      this.field,
      unread.map(([number]) => number),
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
          await this.#map(incOf(entry.run));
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
          for (const piece of part.fold.current(span, [own]))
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

  /** `render(S)` before the fold's finish, spliced from `value`, the row's value as the field
   * opened ({@link Part.spliced}): the root's keyed chunks that hold its nested containers' keys
   * read first, whose presence no value spells, and a tree whose splice cannot place a node
   * rendered from every document of its container. */
  async spliced(value: Value): Promise<Value> {
    if (this.#raw) return value;
    if (this.#adopted) return Fold.render(this.kind, this.#views);
    const wholes = new Set<string>();
    for (;;) {
      const rendered = await this.#loaded(() => {
        this.#presence();
        const each = new Map<string, Value>();
        for (const part of this.#parts.values()) {
          const name = named(part.address);
          const kind = part.container.kind;
          const held = wholes.has(name)
            ? Fold.value(kind, part.view)
            : part.spliced(Fold.reached(value, part.address) ?? Schema.empty(kind) ?? null);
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
      await this.#read(container, wanted);
    }
  }

  /** The root's keyed chunks that hold each nested container's key and the keys of the maps on
   * its way, read: their presence entries render the key, and no value spells them. */
  #presence(): void {
    const root = this.#root;
    if (root.container.content !== "keyed") return;
    for (const address of Fold.addresses(this.kind).slice(1))
      for (let depth = 1; depth <= address.length; depth++) {
        const number = root.fold.directory.find(Keyeds.name(address.slice(0, depth)));
        if (!root.container.holds(number, "slots")) root.container.reader.slots(number);
      }
  }

  /** Reads the root's keyed chunks {@link spliced} needs whatever the value: a check, which holds
   * no value, reads them for the push. */
  async present(): Promise<void> {
    await this.#loaded(() => this.#presence());
  }

  /** The ops that take `S`, every document read, to `written`, minted under `author`'s
   * `counter` and its writer's tie `tie`; `kept`, the first state's adoption, keeping each `_id`
   * it names ({@link Born}). */
  diff(
    written: Value,
    author: Author,
    tie: Tie,
    counter: { next: number },
    kept = false,
  ): Edited[] {
    return Fold.diff(this.kind, this.#views, written, author, tie, counter, kept);
  }

  /** {@link Raw}: whether the row holds a value its kind does not take, as the control holds it or
   * as {@link Field.adopted} adopted it. */
  get raw(): boolean {
    return this.#raw;
  }

  /** Whether {@link Field.adopted} of a row value digested `held` moves the chunks: the window
   * logged an adoption, a write back to the control's value after it included, or the value is
   * not the control's ({@link Adopted}). */
  adopts(held: string): boolean {
    return this.#logged.length > 0 || held !== this.control.digest;
  }

  /** The adoptions {@link Field.adopted} applied, oldest first: the window's logged ones, then the
   * one past them this reader derived, if any. */
  get chain(): readonly Adoption[] {
    return this.#chain;
  }

  /** The adoption this reader derived past the log, which the first view whose row commits on it
   * logs ({@link Adopted}). */
  get fresh(): Adoption | undefined {
    const last = this.#chain[this.#chain.length - 1];
    return last === undefined || last.logged ? undefined : last;
  }

  /** Every logged adoption document read, of any control version. */
  get logs(): readonly Doc<"chunkAdoptions">[] {
    return this.#logs;
  }

  /** {@link Adopted}: a writer for the adoption at index `own` of the value digested `held`: the
   * first of the adoption's chain whose ops meet no other index under its tie, as a push's are
   * refused where they do ({@link Indexed}); every reader derives the same one from the same
   * documents. None for a value its kind does not take ({@link Raw}). */
  async #derive(
    value: Value,
    held: string,
    own: number,
  ): Promise<{ readonly writer: Writer; readonly edits: Edited[] } | undefined> {
    const authors = new Authors(this.field);
    for (let again = 0; ; again++) {
      const writer = authors.adopt(this.control.version, held, again);
      const edits = this.#taken(value, own, writer.tie);
      if (edits === undefined) return undefined;
      if (!(await this.#loaded(() => this.#collides(edits, own, writer.tie))))
        return { writer, edits };
    }
  }

  /** The ops that take every document's `S` to `value`, minted under the adoption's writer at
   * index `own` with `tie`: none when its kind does not take `value` ({@link Raw}), its diff
   * refusing it as an argument's form. The first state's, over the containers {@link Field.first}
   * laid, keeps each `_id` its value names ({@link Born}). */
  #taken(value: Value, own: number, tie: Tie): Edited[] | undefined {
    const first = this.control.version.counter === FIRST.counter && this.#chain.length === 0;
    try {
      return this.diff(value, Author.device(own), tie, { next: 0 }, first);
    } catch (error) {
      if (error instanceof EmbeddedInvalidArgumentError) return undefined;
      throw error;
    }
  }

  /** One adoption applied at its index, or none where its fold refuses its ops. */
  async #take(adoption: Adoption): Promise<boolean> {
    this.#ties.set(adoption.index, adoption.writer.tie);
    const refused = await this.#loaded(() => this.#record(adoption.edits, adoption.index));
    if (refused !== undefined) {
      this.#ties.delete(adoption.index);
      return false;
    }
    this.#chain.push(adoption);
    return true;
  }

  /** `value`'s {@link digest}, hashed only where it is not the value this field last digested. */
  digest(value: Value): string {
    if (this.#digested?.value !== value) this.#digested = { value, digest: digest(value) };
    return this.#digested.digest;
  }

  /** `adopt(control version, row value)` ({@link Adopted}): the window's logged adoptions in
   * order, each the ops that take the chunks as the one before left them to the value it logged
   * under the writer and index it logged, then, where the row's value is not the last of them,
   * the ops that take the chunks to it, under a writer derived from both at the next index; the
   * ops applied, none when the chunks and the log agree with the row. The fold that writes them
   * gives each writer its index in that order. A value its kind does not take, or whose ops its
   * fold refuses, is adopted whole, the chunks left as they stand ({@link Raw}); one of its kind
   * ends that. */
  async adopted(value: Value): Promise<Edited[]> {
    const held = this.digest(value);
    if (this.#reached === held) return [];
    if (!this.adopts(held)) return [];
    await this.all();
    const out: Edited[] = [];
    if (this.#chain.length === 0)
      for (const doc of this.#logged) {
        const bytes = Hex.decode(doc.writer);
        const writer = bytes === undefined ? undefined : Writer.decode(bytes);
        const edits =
          writer === undefined ? undefined : this.#taken(doc.value, doc.index, writer.tie);
        if (writer === undefined || edits === undefined)
          throw new EmbeddedInvariantError("chunked: a logged adoption its kind does not take");
        const adoption = {
          writer,
          index: doc.index,
          digest: doc.digest,
          value: doc.value,
          edits,
          logged: true,
        };
        if (!(await this.#take(adoption)))
          throw new EmbeddedInvariantError("chunked: a logged adoption refused");
        out.push(...edits);
        this.#reached = doc.digest;
      }
    this.bytes = sized(value);
    if ((this.#reached ?? this.control.digest) === held) {
      this.#raw = false;
      this.#adopted ||= out.length > 0;
      return out;
    }
    const own = this.control.writers + this.#chain.length;
    const derived = await this.#derive(value, held, own);
    this.#reached = held;
    const adoption =
      derived === undefined
        ? undefined
        : { ...derived, index: own, digest: held, value, logged: false };
    if (adoption === undefined || !(await this.#take(adoption))) {
      this.#raw = true;
      this.#adopted ||= out.length > 0;
      return out;
    }
    this.#raw = false;
    this.#adopted = true;
    out.push(...adoption.edits);
    return out;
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
  async judge(edits: readonly Edited[], own: number): Promise<Judged> {
    return await this.#loaded(() => this.#judged(edits, own));
  }

  /** Whether every place `edits` spell under a writer's index carries that writer's tie: the
   * pusher's `tie` at its own index `own`, and at every other the tie of the writer the dictionary
   * gives it, or this field's adoption's; and whether no other writer a place names or a placed
   * key's chunk holds carries the pusher's tie, two ties colliding. A row spells those ties, which
   * the fold derives and never trusts ({@link Indexed}); `unnamed` where an index is neither,
   * `crowded` where a placed key's chunk holds another writer under the pusher's tie. */
  async tied(edits: readonly Edited[], own: number, tie: Tie): Promise<Tied> {
    for (const edited of edits)
      for (const op of edited.ops)
        for (const span of op.spans)
          for (const element of span.run) {
            if (element.kind !== "at" || typeof element.author.who !== "number") continue;
            const index = element.author.who;
            if (index === own || this.#ties.has(index)) continue;
            const named = await this.store.named(this.field, index);
            this.#ties.set(index, named === null ? undefined : writerTie(named.writer));
          }
    return await this.#loaded(() => this.#tied(edits, own, tie));
  }

  #tied(edits: readonly Edited[], own: number, tie: Tie): Tied {
    let unnamed = false;
    const tables = new Map<Inc, Map<number, Tie>>();
    for (const edited of edits) {
      const fold = this.#part(edited.address).fold;
      for (const op of edited.ops)
        for (const span of op.spans) {
          for (const element of span.run) {
            if (element.kind !== "at" || typeof element.author.who !== "number") continue;
            const index = element.author.who;
            const held = index === own ? tie : this.#ties.get(index);
            if (held === undefined) unnamed = true;
            else if (!held.equal(element.tie) || (index !== own && held.equal(tie)))
              return { kind: "untied", index, spelled: element.tie, held };
          }
          if (PLACING.has(op.kind) && Field.#crowds(fold, span, own, tie, tables))
            return { kind: "crowded" };
        }
    }
    return { kind: unnamed ? "unnamed" : "tied" };
  }

  /** Whether an index but `own` carries `tie` among the places `edits` spell or in a chunk a key
   * they put lands in, every tie read from the chunks alone. */
  #collides(edits: readonly Edited[], own: number, tie: Tie): boolean {
    const tables = new Map<Inc, Map<number, Tie>>();
    for (const edited of edits) {
      const fold = this.#part(edited.address).fold;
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
          if (PLACING.has(op.kind) && Field.#crowds(fold, span, own, tie, tables)) return true;
        }
    }
    return false;
  }

  /** Whether a chunk `span` puts a key in holds an index but `own` under `tie`. */
  static #crowds(
    this: void,
    fold: Fold,
    span: Span,
    own: number,
    tie: Tie,
    tables: Map<Inc, Map<number, Tie>>,
  ): boolean {
    for (const piece of fold.current(span, [own])) {
      const inc = incOf(piece.run);
      let table = tables.get(inc);
      if (table === undefined) {
        table = Field.#tables(fold.chunk(inc).text);
        tables.set(inc, table);
      }
      for (const [index, held] of table) if (index !== own && held.equal(tie)) return true;
    }
    return false;
  }

  /** The tie each writer index a chunk's keys name carries there. */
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
      const part = this.#part(edited.address);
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
            const was = Values.object(item.value)?.[key];
            if (was !== undefined) bytes -= sized(was);
          }
      }
    }
    return { held, bytes };
  }

  /** {@link Bounded}: the item a drop or a set names as the state holds it before the record,
   * noted once in `taken` with whether a drop takes it whole or the keys sets assign anew. */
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
      case "ahead":
        return 0;
    }
  }

  /** A record applied to every container it reaches, or refused whole: its trees' first, so one
   * past its {@link Depth} puts back only trees, and its texts' last, whose chunks {@link need}
   * read. A record that stops at a document its reader has not read is put back from every
   * container. */
  #record(edits: readonly Edited[], own: number, rank?: Rank): Error | undefined {
    const done: Part[] = [];
    try {
      for (const edited of this.#ordered(edits)) {
        const part = this.#part(edited.address);
        const refused = part.record(edited.ops, own, rank);
        if (refused !== undefined) {
          for (const each of done) each.undo();
          return refused;
        }
        done.push(part);
      }
    } catch (error) {
      for (const each of done) each.undo();
      throw error;
    }
    return undefined;
  }

  /** `edits` by container: trees, then lists and keyed containers, then texts and rich texts. */
  #ordered(edits: readonly Edited[]): Edited[] {
    const rank = (edited: Edited): number => {
      const content = this.#part(edited.address).container.content;
      return content === "tree" ? 0 : content === "text" || content === "marks" ? 2 : 1;
    };
    return [...edits].sort((a, b) => rank(a) - rank(b));
  }

  /** A record's ops applied, its bytes the ones {@link judge} found; a record the fold refuses is
   * put back whole and its refusal answered. */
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

  /** Writes back every document the fold touched in each container, re-keying and splitting past
   * the chunk bound, at `version`, the keyed chunks dropping each principal's floors at or below
   * its front in `fronts`: a rich text's value chunks its finish reaches read first. */
  async finish(version: number, fronts: readonly Front[] = []): Promise<Written[]> {
    for (const part of this.#parts.values())
      await part.container.load(new Map(part.fold.reached.map((number) => [number, "slots"])));
    const next = { inc: this.next };
    const written: Written[] = [];
    for (const part of this.#parts.values()) {
      part.collect(fronts);
      written.push({
        address: part.address,
        ...part.finish(next, version),
        container: part.container,
      });
    }
    this.next = next.inc;
    return written;
  }

  /** The value as a fold leaves it before its finish, spliced from `old`, the row's value, its
   * bytes counted again. */
  async value(old: Value): Promise<Value> {
    const value = await this.spliced(old);
    this.bytes = sized(value);
    return value;
  }

  /** The ops that take `S` to `written` ({@link Diff}), minted under `author`'s `counter`, one
   * entry a container they change: a keyed container's on its value spliced from `value`, the
   * row's as the field opened; a text's, a rich text's and a list's on the chunks that cover the
   * units between the common prefix and suffix of that value and `written`'s, one unit past each;
   * a tree's on every document of its container. */
  async correction(
    value: Value,
    written: Value,
    author: Author,
    tie: Tie,
    counter: { next: number },
  ): Promise<Edited[]> {
    const out: Edited[] = [];
    for (const part of this.#parts.values()) {
      const address = part.address;
      const empty = Schema.empty(part.container.kind) ?? null;
      const row = address.length === 0 ? value : (Fold.reached(value, address) ?? empty);
      const now = address.length === 0 ? written : (Fold.reached(written, address) ?? empty);
      const ops = await this.#corrected(part, row, now, author, tie, counter);
      if (ops.length > 0) out.push({ address, ops });
    }
    return out;
  }

  async #corrected(
    part: Part,
    row: Value,
    now: Value,
    author: Author,
    tie: Tie,
    counter: { next: number },
  ): Promise<Op[]> {
    const container = part.container;
    const kind = container.kind;
    const old = await this.#loaded(() =>
      this.#adopted ? Fold.value(kind, part.view) : part.spliced(row),
    );
    if (old === undefined) throw new EmbeddedInvariantError("chunked: a container unspliced");
    if (container.content === "keyed") {
      const keyeds = new Keyeds(kind);
      return keyeds.diff(keyeds.held(old), now);
    }
    if (container.content === "tree") {
      const subtrees = new Subtrees(old, now);
      const standing = await this.#loaded(() => subtrees.standing(part.fold));
      const wanted = new Map<Inc, Payload>();
      for (const node of standing) wanted.set(incOf(node.key.run), "chunk");
      await this.#read(container, wanted);
      return Tree.corrected(
        standing,
        subtrees.written,
        author,
        tie,
        counter,
        part.fold.router,
        kind.kind === "tree" ? kind.item : undefined,
      );
    }
    if (Values.equal(old, now)) return [];
    const units = Field.#units(container.content, old, now);
    let prefix = 0;
    while (prefix < units.old && prefix < units.now && units.same(prefix, prefix)) prefix += 1;
    let suffix = 0;
    while (
      suffix < Math.min(units.old, units.now) - prefix &&
      units.same(units.old - 1 - suffix, units.now - 1 - suffix)
    )
      suffix += 1;
    const covering = this.#covering(part, Math.max(0, prefix - 1), units.old - suffix + 1);
    const wanted = new Map<Inc, Payload>();
    for (const entry of covering.entries)
      if (!container.holds(entry.inc, "chunk")) wanted.set(entry.inc, "chunk");
    await this.#read(container, wanted);
    const chunks = covering.entries.map((entry) => part.fold.chunk(entry.inc));
    const first = covering.entries[0];
    const start = first?.at ?? covering.past;
    let end = covering.past;
    const last = covering.entries[covering.entries.length - 1];
    if (last !== undefined) end = last.at + part.fold.chunk(last.inc).text.chars;
    const view = {
      router: part.fold.router,
      maps: part.fold.maps,
      chunks,
      ids: [],
      slots: [],
      values: part.container.named(chunks),
    };
    return Fold.ops(
      kind,
      view,
      units.part(start, units.now - (units.old - end)),
      author,
      tie,
      counter,
    );
  }

  /** A text's, rich text's or list's value and its written one as units: chars, chars with the
   * marks over each, or items; and the written one's units `from` to `to` as a value of the kind. */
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
        same: (at, to) => Values.equal(old[at] ?? null, now[to] ?? null),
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

  /** Each char of a rich text spelled with the marks over it. */
  static #styled(text: string, marks: readonly Shown[]): string[] {
    const chars = Array.from(text);
    const over: string[][] = chars.map(() => []);
    for (const mark of marks) {
      const spelled = `${mark.key}\u0000${Values.encode(mark.value).join(",")}`;
      for (let at = mark.from; at < mark.to; at++) over[at]?.push(spelled);
    }
    return chars.map((char, at) => `${char}\u0001${(over[at] ?? []).sort().join("\u0001")}`);
  }

  /** The chunks of `part` that cover units `from` to `to` of its value as `S` stands, each with
   * the unit it starts at, and the unit past the last. */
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

  /** Whether an outside write's adoption moved `S`, which no kept state of a writer stands on. */
  get adopting(): boolean {
    return this.#adopted;
  }

  /** {@link Applied}: the documents `S` moved past their bytes as stored, each as it stands. */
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

  /** {@link Applied}: `S` as a kept state left it, each document it moved read as stored and
   * standing as it moved it, reached as a record's ops reach it, and the maps a moved index chunk's
   * entries go through read. */
  async stand(kept: Pick<Kept, "docs" | "bytes">): Promise<void> {
    for (const doc of kept.docs) {
      const part = this.#part(doc.address);
      const container = part.container;
      await this.#read(container, new Map([[doc.inc, doc.holding]]));
      const stored = doc.holding === "chunk" ? container.chunk(doc.inc) : undefined;
      container.stand(doc.inc, doc.holding, new Uint8Array(doc.bytes));
      if (stored !== undefined) part.fold.stand(doc.inc, stored);
      if (doc.holding === "ids")
        for (const entry of container.idsAt(doc.inc)?.entries ?? [])
          await this.#map(incOf(entry.run));
    }
    this.bytes = kept.bytes;
  }

  /** A text's ops applied to `S` one by one. */
  step(op: Op, own: number): void {
    this.#root.fold.step(op, [own]);
  }

  /** Ops minted on a state that resolved the writer of index `own`, spelled as its row logs
   * them: that writer's keys and ids by its name, {@link OWN}, which the fold resolves to its
   * index. */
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
    return edits.map((edited) => ({ address: edited.address, ops: edited.ops.map(spelled) }));
  }

  static router(this: void, router: Router): Uint8Array {
    const out = new Bytes();
    router.write(out);
    return out.finish();
  }
}
