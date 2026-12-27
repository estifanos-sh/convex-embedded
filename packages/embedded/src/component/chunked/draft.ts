/** docs/engineering/shape.yaml, Engines */
import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { Reader } from "../../lib/reader";
import { Writer as Bytes } from "../../lib/writer";
import { Chunk } from "../../sequence/chunk/codec";
import { Counts } from "../../sequence/chunk/counts";
import {
  type Address,
  type Bound,
  type Chunks,
  type Content,
  Fold,
} from "../../sequence/chunk/fold";
import { Ids } from "../../sequence/chunk/ids";
import { Directory } from "../../sequence/chunk/directory";
import { type Index, itemEdge, type Keyed, keyEdge } from "../../sequence/chunk/index";
import { ItemId } from "../../sequence/chunk/items";
import { resolveRun, type Inc } from "../../sequence/chunk/key";
import type { KeyMaps } from "../../sequence/chunk/keymaps";
import { KeyMap } from "../../sequence/chunk/map";
import { Names } from "../../sequence/chunk/names";
import type { Node } from "../../sequence/chunk/node";
import { type Op, readOps, writeOps } from "../../sequence/chunk/op";
import type { Rank } from "../../sequence/chunk/rank";
import { Tie } from "../../sequence/chunk/tie";
import { Router } from "../../sequence/chunk/router";
import { Slots } from "../../sequence/chunk/slots";
import type { Span } from "../../sequence/chunk/text";
import { Valued, type Applied } from "../../sequence/chunk/valued";
import { Values as MarkValues } from "../../sequence/chunk/values";
import type { Kind } from "../../sequence/schema";
import { Engine, writeKind } from "../engine";
import { BOUND, Container, type Payload } from "./container";
import type { Framed } from "../../../../../docs/spec/fields/conflicts.yaml";
import type {
  Bounded,
  Keeps,
  Hold,
  Paged,
  Valued as Held,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Cost } from "../../../../../docs/spec/principles.yaml";
import type { Indexed } from "../../../../../docs/spec/sync/peers.yaml";

const DOCS = ["chunk", "ids", "slots", "values"] as const;
const MAP = 8;

type Doc = (typeof DOCS)[number];

const JUDGE = { none: 0, bytes: 1, held: 2, admit: 3, adopt: 4 } as const;
const REFUSED = [undefined, "held", "over", "untied", "crowded", "unnamed", "collided"] as const;
const ITEMS = { held: 1, unheld: 2 } as const;
export const TAGS = { chunk: 4, ids: 5, slots: 6, values: 7 } as const;
const HOLDING = [undefined, undefined, undefined, undefined, ...DOCS] as const;
const SHELVES = { text: undefined, keyed: 2, marks: 3, list: 1, tree: 1 } as const;
const ROUTER = 0;
const OUTCOME = { folded: 0, unlent: 1, unnamed: 2, unread: 3 } as const;

export interface Handed {
  readonly address: Address;
  readonly tag: number;
  readonly number: Inc | undefined;
  readonly bytes: Uint8Array | undefined;
}

const sameAddress = (a: Address, b: Address): boolean =>
  a.length === b.length && a.every((key, at) => b[at] === key);

const housed = (address: Address): boolean => address.some((key) => key.startsWith("$"));

const writeAddress = (out: Bytes, address: Address): void => {
  out.count(address.length);
  for (const key of address) out.str(key);
};

const readAddress = (reader: Reader): Address =>
  Array.from({ length: reader.count() }, () => reader.str());

export interface Stood {
  readonly number: Inc;
  readonly payload: Payload;
  readonly bytes: Uint8Array;
}

interface Residue {
  readonly chunks: ReadonlySet<Inc>;
  readonly ids: ReadonlySet<Inc>;
  readonly changed: ReadonlySet<Inc>;
  readonly slots: ReadonlySet<Inc>;
  readonly restocked: ReadonlySet<Inc>;
  readonly values: ReadonlySet<Inc>;
  readonly counts: Counts;
}

export interface Folded {
  readonly router: Router;
  readonly index: Index | undefined;
  readonly directory: Keyed | undefined;
  readonly valued: Valued;
  readonly maps: readonly KeyMap[];
  readonly chunks: readonly Chunk[];
  readonly ids: readonly Ids[];
  readonly slots: readonly Slots[];
  readonly applied: Applied;
  readonly encoded: ReadonlyMap<Inc, Uint8Array>;
}

export interface Change {
  readonly draft: Draft | undefined;
  readonly address: Address;
  readonly ops: readonly Op[];
}

/** {@link Bounded} {@link Indexed} */
export type Judge =
  | "none"
  | "bytes"
  | "held"
  | { readonly kind: "admit" | "adopt"; readonly tie: Tie };

/** {@link Bounded} {@link Indexed} */
export type Refusal =
  | { readonly kind: "held" | "over" | "crowded" | "unnamed" | "collided" }
  | { readonly kind: "untied"; readonly index: number; readonly spelled: Tie; readonly held: Tie };

export interface Write {
  readonly own: number;
  readonly rank: Rank | undefined;
  readonly judge: Judge;
  readonly limit: number | undefined;
  readonly changes: readonly Change[];
}

export interface Ran {
  readonly refused: Refusal | undefined;
  readonly bytes: number;
  /** {@link Keeps} */
  readonly whole: boolean;
  /** {@link Keeps} */
  readonly floored: boolean;
  readonly applied: readonly {
    readonly change: number;
    readonly ops: readonly Op[];
    readonly under: readonly ItemId[];
  }[];
}

interface Placed {
  readonly draft: Draft;
  /** docs/spec/fields/kinds.yaml, Composed */
  readonly address: Address;
}

export interface Call {
  readonly kind: Kind;
  readonly parts: readonly (Placed & { readonly own: number | undefined })[];
  /** {@link Cost} */
  readonly beside: readonly Placed[];
  /** docs/spec/fields/kinds.yaml, Composed */
  readonly items: keyof typeof ITEMS;
  readonly writes: readonly Write[];
  /** {@link Indexed} */
  readonly ties: ReadonlyMap<number, Tie | undefined>;
  readonly bytes: number;
  readonly finish:
    | { readonly bound: Bound; readonly version: number; readonly next: number }
    | undefined;
}

export type Outcome = Wrote | { readonly kind: "unread"; readonly indexes: readonly number[] };

export interface Wrote {
  readonly kind: "folded";
  readonly ran: readonly Ran[];
  readonly moved: ReadonlyMap<Draft, readonly Stood[]>;
  /** {@link Paged} */
  readonly same: boolean;
  readonly next: number | undefined;
}

class Loan {
  readonly #lent = new Map<string, { holding: Doc; number: Inc; bytes: Uint8Array }>();
  #unheld: { readonly error: unknown } | undefined;

  constructor(private readonly reader: Chunks) {}

  lend(holding: Doc, number: Inc): void {
    const key = `${holding} ${number}`;
    if (this.#lent.has(key)) return;
    try {
      this.#lent.set(key, { holding, number, bytes: this.read(holding, number) });
    } catch (error) {
      this.#unheld ??= { error };
    }
  }

  /** {@link Cost} */
  whole(): void {
    if (this.#unheld !== undefined) throw this.#unheld.error;
  }

  bytes(holding: Doc, number: Inc): Uint8Array | undefined {
    return this.#lent.get(`${holding} ${number}`)?.bytes;
  }

  handed(address: Address): Handed[] {
    return [...this.#lent.values()].map(({ holding, number, bytes }) => ({
      address,
      tag: TAGS[holding],
      number,
      bytes,
    }));
  }

  read(holding: Doc, number: Inc): Uint8Array {
    const payload = holding === "values" ? "slots" : holding;
    const stored = this.reader.stored?.(number, payload);
    if (stored !== undefined) return stored;
    switch (holding) {
      case "chunk":
        return this.reader.read(number).encode();
      case "ids":
        return this.#held(this.reader.ids?.(number)).encode();
      case "slots":
        return this.#held(this.reader.slots?.(number)).encode();
      case "values":
        return this.#held(this.reader.values?.(number)).encode();
    }
  }

  #held<T>(document: T | undefined): T {
    if (document === undefined)
      throw new EmbeddedInvariantError("chunked: a document its container does not hold");
    return document;
  }
}

export class Draft {
  readonly content: Content;
  #valued: Valued;
  #residue: Residue = {
    chunks: new Set(),
    ids: new Set(),
    changed: new Set(),
    slots: new Set(),
    restocked: new Set(),
    values: new Set(),
    counts: new Counts(),
  };
  #finished: Folded | undefined;

  constructor(
    readonly kind: Kind,
    readonly router: Router,
    readonly maps: KeyMaps,
    private readonly reader: Chunks,
    private readonly index?: Index,
    readonly directory: Keyed = new Directory(keyEdge),
    valued: Valued = new Valued(),
  ) {
    this.content = new Fold(kind).content;
    this.#valued = valued;
  }

  get finished(): Folded | undefined {
    return this.#finished;
  }

  get untouched(): boolean {
    const { chunks, ids, changed, slots, restocked, values, counts } = this.#residue;
    return (
      chunks.size + ids.size + changed.size + slots.size + restocked.size + values.size === 0 &&
      counts.counts.size === 0
    );
  }

  get unmoved(): Folded {
    return {
      router: this.router,
      index: this.index,
      directory: this.directory,
      valued: this.#valued,
      maps: [],
      chunks: [],
      ids: [],
      slots: [],
      applied: { written: [], dropped: [] },
      encoded: new Map(),
    };
  }

  /** {@link Paged} */
  chunk(inc: Inc): Chunk {
    this.router.rank(inc);
    const read = this.reader.read(inc);
    this.stand(inc, read);
    return read;
  }

  holds(inc: Inc): boolean {
    return this.#residue.chunks.has(inc);
  }

  current(span: Span, names: readonly number[]): Span[] {
    return this.maps.current(
      { run: resolveRun(span.run, names), off: span.off, len: span.len },
      Number.MAX_SAFE_INTEGER,
      new Set(),
    );
  }

  placed(id: ItemId): { readonly key: Span; readonly node: Node | undefined } | undefined {
    const entry = this.#ids(this.#indexed.find(id)).get(id);
    if (entry === undefined) return undefined;
    const pieces = this.maps.current(
      { run: entry.run, off: entry.off, len: 1 },
      Number.MAX_SAFE_INTEGER,
      new Set(),
    );
    const key = pieces[0];
    if (key === undefined || pieces.length !== 1)
      throw new EmbeddedInvariantError(
        "sequence: an item's key that is not one key of the standing incarnations",
      );
    return { key, node: entry.node };
  }

  /** {@link Held} */
  named(id: number): Value {
    const number = this.#valued.find(id);
    if (number === undefined)
      throw new EmbeddedInvariantError("chunked: a rich text's value chunk");
    return Valued.lookup([this.#values(number)], id);
  }

  /** {@link Hold} {@link Paged} */
  stand(inc: Inc, stored: Chunk): void {
    if (this.holds(inc)) return;
    if (this.content === "marks") this.#residue.counts.count(stored, -1);
    this.#residue = { ...this.#residue, chunks: new Set([...this.#residue.chunks, inc]) };
  }

  /** {@link Bounded} {@link Framed} {@link Keeps} {@link Paged} */
  static write(this: void, call: Call): Outcome {
    const at = new Map(call.parts.map(({ draft }, index) => [draft, index]));
    const loans = call.parts.map(({ draft }) => new Loan(draft.reader));
    for (const write of call.writes)
      for (const { draft, ops } of write.changes)
        if (draft !== undefined) draft.#lend(Draft.#loan(loans, at.get(draft)), ops, write.own);
    call.parts.forEach(({ draft }, part) => {
      const loan = Draft.#loan(loans, part);
      draft.#lendValues(loan);
      if (call.finish !== undefined) draft.#lendResidue(loan);
    });
    for (const loan of loans) loan.whole();
    const placed = [...call.parts, ...call.beside];
    const state = Draft.state(placed);
    const absent: Handed[] = [];
    for (;;) {
      const handed = [
        ...state,
        ...absent,
        ...call.parts.flatMap(({ address }, part) => Draft.#loan(loans, part).handed(address)),
      ];
      const reader = Engine.written((out) => Draft.#call(out, call, handed));
      const outcome = reader.byte();
      if (outcome === OUTCOME.folded) return Draft.#outcome(call, loans, reader);
      if (outcome === OUTCOME.unnamed) throw Container.UNNAMED();
      if (outcome === OUTCOME.unread)
        return {
          kind: "unread",
          indexes: Array.from({ length: reader.count() }, () => reader.u32()),
        };
      for (let n = reader.count(); n > 0; n--) {
        const address = readAddress(reader);
        const tag = reader.byte();
        const holding = HOLDING[tag];
        const number = holding === undefined ? undefined : reader.u32();
        const part = call.parts.findIndex((each) => sameAddress(each.address, address));
        const loan = loans[part];
        if (holding !== undefined && number !== undefined && loan !== undefined) {
          if (loan.bytes(holding, number) !== undefined)
            throw new EmbeddedInvariantError(`chunked: the engine asked twice for ${holding}`);
          loan.lend(holding, number);
        } else if (
          holding === undefined &&
          housed(address) &&
          !placed.some((each) => sameAddress(each.address, address))
        )
          absent.push({ address, tag, number: undefined, bytes: undefined });
        else throw new EmbeddedInvariantError("chunked: the engine named no document");
      }
      for (const loan of loans) loan.whole();
    }
  }

  /** {@link Indexed} */
  static wrote(this: void, call: Omit<Call, "ties">): Wrote {
    const outcome = Draft.write({ ...call, ties: new Map() });
    if (outcome.kind === "unread")
      throw new EmbeddedInvariantError("chunked: an unjudged write asked the dictionary");
    return outcome;
  }

  static #loan(this: void, loans: readonly Loan[], at: number | undefined): Loan {
    const loan = at === undefined ? undefined : loans[at];
    if (loan === undefined)
      throw new EmbeddedInvariantError("chunked: a record names a container the call left out");
    return loan;
  }

  /** {@link Cost} */
  static state(this: void, placed: readonly Placed[]): Handed[] {
    const out: Handed[] = [];
    const housings = new Set<string>();
    for (const { draft, address } of placed) {
      out.push({
        address,
        tag: ROUTER,
        number: undefined,
        bytes: Bytes.encode((inner) => draft.router.write(inner)),
      });
      const tag = SHELVES[draft.content];
      const shelves = draft.#shelves();
      if (tag !== undefined && shelves !== undefined)
        out.push({ address, tag, number: undefined, bytes: shelves });
      const housing = housed(address) ? address : [];
      const key = housing.join("\u0000");
      if (housings.has(key)) continue;
      housings.add(key);
      for (const map of draft.maps.all)
        out.push({
          address: housing,
          tag: MAP,
          number: map.inc,
          bytes: Bytes.encode((inner) => map.write(inner)),
        });
    }
    return out;
  }

  static #call(this: void, out: Bytes, call: Call, handed: readonly Handed[]): void {
    writeKind(out, call.kind);
    out.bool(false);
    out.u32(0);
    out.i64(call.bytes);
    const bound = call.finish?.bound ?? BOUND;
    for (const size of [bound.bytes, bound.chars, bound.runs]) out.u32(size);
    out.bool(call.finish !== undefined);
    if (call.finish !== undefined) {
      out.u32(call.finish.version);
      out.u32(call.finish.next);
    }
    out.bool(false);
    out.byte(ITEMS[call.items]);
    out.count(call.parts.length);
    for (const { draft, address, own } of call.parts) {
      writeAddress(out, address);
      out.bool(own !== undefined);
      if (own !== undefined) out.u32(own);
      draft.#residueWrite(out);
    }
    out.count(call.writes.length);
    for (const write of call.writes) {
      out.u32(write.own);
      out.bool(write.rank !== undefined);
      write.rank?.write(out);
      const { judge } = write;
      out.byte(JUDGE[typeof judge === "string" ? judge : judge.kind]);
      out.bool(write.limit !== undefined);
      if (write.limit !== undefined) out.i64(write.limit);
      if (typeof judge !== "string") Draft.#tie(out, judge.tie);
      out.count(write.changes.length);
      for (const { address, ops } of write.changes) {
        writeAddress(out, address);
        out.bytes(Bytes.encode((inner) => writeOps(inner, ops, new Names(1, 1))));
      }
    }
    out.count(call.ties.size);
    for (const [index, tie] of call.ties) {
      out.u32(index);
      out.bool(tie !== undefined);
      if (tie !== undefined) Draft.#tie(out, tie);
    }
    Draft.hand(out, handed, true);
  }

  static #tie(this: void, out: Bytes, tie: Tie): void {
    out.u64((BigInt(tie.hi) << 32n) | BigInt(tie.lo));
  }

  static #untie(this: void, reader: Reader): Tie {
    const tie = reader.u64();
    return new Tie(Number(tie >> 32n), Number(tie & 0xffffffffn));
  }

  /** {@link Bounded} {@link Indexed} */
  static #refusal(this: void, reader: Reader): Refusal | undefined {
    const kind = REFUSED[reader.byte()];
    if (kind !== "untied") return kind === undefined ? undefined : { kind };
    return { kind, index: reader.u32(), spelled: Draft.#untie(reader), held: Draft.#untie(reader) };
  }

  /** {@link Cost} */
  static hand(this: void, out: Bytes, handed: readonly Handed[], mapped: boolean): void {
    out.bool(mapped);
    out.count(handed.length);
    for (const { address, tag, number, bytes } of handed) {
      writeAddress(out, address);
      out.byte(tag);
      if (number !== undefined) out.u32(number);
      out.bool(bytes !== undefined);
      if (bytes !== undefined) out.bytes(bytes);
    }
  }

  /** {@link Cost} */
  document(tag: number, number: Inc | undefined): Uint8Array | undefined {
    if (tag === ROUTER) return Bytes.encode((out) => this.router.write(out));
    if (tag === SHELVES[this.content]) return this.#shelves();
    const holding = HOLDING[tag];
    return holding === undefined || number === undefined
      ? undefined
      : new Loan(this.reader).read(holding, number);
  }

  static #outcome(call: Call, loans: readonly Loan[], reader: Reader): Wrote {
    const ran = Array.from({ length: reader.count() }, (): Ran => {
      const refused = Draft.#refusal(reader);
      const bytes = reader.i64();
      const [whole, floored] = [reader.bool(), reader.bool()];
      const applied = Array.from({ length: reader.count() }, (_, change) => {
        readAddress(reader);
        const ops = Reader.whole(reader.bytes(), (inner) => readOps(inner, new Names(1, 1)));
        const under = Array.from({ length: reader.count() }, () => {
          const id = ItemId.decode(reader.str());
          if (id === undefined)
            throw new EmbeddedInvariantError("chunked: the engine named no node");
          return id;
        });
        return { change, ops, under };
      });
      return { refused, bytes, whole, floored, applied };
    });
    const [finishing, split] = [reader.bool(), reader.bool()];
    const next = reader.u32();
    const moved = new Map<Draft, Stood[]>();
    call.parts.forEach(({ draft }, part) => {
      moved.set(draft, draft.#recorded(reader, Draft.#loan(loans, part)));
    });
    if (!finishing) return { kind: "folded", ran, moved, same: false, next: undefined };
    return { kind: "folded", ran, moved, same: !split, next };
  }

  #lend(loan: Loan, ops: readonly Op[], own: number): void {
    const listed = this.content === "list" || this.content === "tree";
    for (const op of ops) {
      for (const span of op.spans)
        for (const piece of this.current(span, [own])) this.#lendKey(loan, piece);
      const inner = op.kind === "ahead" ? op.op : op;
      if (!listed) continue;
      if (inner.kind === "set" || inner.kind === "move")
        this.#lendItem(loan, inner.id.resolved([own]));
      if (inner.kind === "drop")
        for (const id of inner.items.ids) this.#lendItem(loan, id.resolved([own]));
      if (inner.kind === "put" || inner.kind === "nest")
        for (const { id } of inner.items) loan.lend("ids", this.#indexed.find(id.resolved([own])));
    }
  }

  #lendKey(loan: Loan, { run }: Span): void {
    const inc = run[0]?.kind === "inc" ? run[0].inc : undefined;
    if (inc !== undefined && this.router.holds(inc)) loan.lend("chunk", inc);
  }

  /** {@link Cost} */
  #lendItem(loan: Loan, id: ItemId): void {
    const number = this.#indexed.find(id);
    loan.lend("ids", number);
    if (loan.bytes("ids", number) === undefined) return;
    const placed = this.placed(id);
    if (placed !== undefined) this.#lendKey(loan, placed.key);
  }

  /** {@link Held} */
  #lendValues(loan: Loan): void {
    if (this.content !== "marks") return;
    for (const { number } of this.#valued.shelves) loan.lend("values", number);
  }

  #lendResidue(loan: Loan): void {
    for (const inc of this.#residue.chunks) loan.lend("chunk", inc);
    for (const number of this.#residue.ids) loan.lend("ids", number);
    for (const number of this.#residue.slots) loan.lend("slots", number);
    for (const number of this.#residue.values) loan.lend("values", number);
  }

  #residueWrite(out: Bytes): void {
    const { chunks, ids, changed, slots, restocked, values, counts } = this.#residue;
    const numbers = (of: ReadonlySet<number>): void => {
      out.count(of.size);
      for (const number of of) out.u32(number);
    };
    for (const each of [chunks, ids, changed, slots, restocked, values]) numbers(each);
    out.count(counts.counts.size);
    for (const [id, count] of counts.counts) {
      out.u32(id);
      out.i64(count);
    }
    numbers(counts.given);
  }

  #recorded(reader: Reader, loan: Loan): Stood[] {
    const numbers = (): Set<number> =>
      new Set(Array.from({ length: reader.count() }, () => reader.u32()));
    const [chunks, ids, changed] = [numbers(), numbers(), numbers()];
    const [slots, restocked, values] = [numbers(), numbers(), numbers()];
    const counts = new Counts();
    for (let n = reader.count(); n > 0; n--) counts.counts.set(reader.u32(), reader.i64());
    for (const id of numbers()) counts.given.add(id);
    this.#residue = { chunks, ids, changed, slots, restocked, values, counts };
    this.#valued = Reader.whole(reader.bytes(), Valued.read);
    const moved: Stood[] = [];
    for (let n = reader.count(); n > 0; n--) {
      const { holding, number, bytes } = Draft.#document(reader);
      const lent = loan.bytes(holding, number);
      if (lent !== undefined && Draft.#same(bytes, lent)) continue;
      moved.push({ number, payload: holding === "values" ? "slots" : holding, bytes });
    }
    if (reader.bool()) this.#finished = this.#finishedRead(reader);
    return moved;
  }

  #finishedRead(reader: Reader): Folded {
    const router = Reader.whole(reader.bytes(), Router.read);
    const shelves = reader.bool() ? reader.bytes() : new Uint8Array();
    const listed = this.content === "list" || this.content === "tree";
    const index = listed
      ? Reader.whole(shelves, (reader) => Directory.read(reader, itemEdge))
      : undefined;
    const directory =
      this.content === "keyed"
        ? Reader.whole(shelves, (reader) => Directory.read(reader, keyEdge))
        : undefined;
    const valued =
      this.content === "marks" ? Reader.whole(shelves, Valued.read) : this.#valued.clone();
    const maps = Array.from({ length: reader.count() }, () =>
      Reader.whole(reader.bytes(), KeyMap.read),
    );
    const chunks: Chunk[] = [];
    const ids: Ids[] = [];
    const slots: Slots[] = [];
    const written: MarkValues[] = [];
    const encoded = new Map<Inc, Uint8Array>();
    for (let n = reader.count(); n > 0; n--) {
      const { holding, number, bytes } = Draft.#document(reader);
      encoded.set(number, bytes);
      if (holding === "ids") ids.push(Ids.decode(bytes, number));
      else if (holding === "slots") slots.push(Slots.decode(bytes, number));
      else if (holding === "values") written.push(MarkValues.decode(bytes, number));
      else if (listed) chunks.push(Chunk.decodeList(bytes, number));
      else chunks.push(Chunk.decode(bytes, number));
    }
    const dropped = Array.from({ length: reader.count() }, () => reader.u32());
    const applied = { written, dropped };
    return { router, index, directory, valued, maps, chunks, ids, slots, applied, encoded };
  }

  get #indexed(): Index {
    if (this.index === undefined)
      throw new EmbeddedInvariantError("sequence: a container with no id index");
    return this.index;
  }

  #ids(number: Inc): Ids {
    const held = this.reader.ids?.(number);
    if (held === undefined)
      throw new EmbeddedInvariantError("sequence: a container with no id index");
    return held;
  }

  #values(number: Inc): MarkValues {
    const held = this.reader.values?.(number);
    if (held === undefined) throw new EmbeddedInvariantError("chunked: a rich text's value chunk");
    return held;
  }

  #shelves(): Uint8Array | undefined {
    switch (this.content) {
      case "text":
        return undefined;
      case "keyed":
        return Bytes.encode((out) => this.directory.write(out));
      case "marks":
        return Bytes.encode((out) => this.#valued.write(out));
      case "list":
      case "tree":
        return Bytes.encode((out) => this.#indexed.write(out));
    }
  }

  static #document(reader: Reader): { holding: Doc; number: Inc; bytes: Uint8Array } {
    const holding = HOLDING[reader.byte()];
    if (holding === undefined)
      throw new EmbeddedInvariantError("chunked: the engine named no document kind");
    return { holding, number: reader.u32(), bytes: reader.bytes() };
  }

  static #same(a: Uint8Array, b: Uint8Array): boolean {
    return a.length === b.length && a.every((byte, at) => b[at] === byte);
  }
}
