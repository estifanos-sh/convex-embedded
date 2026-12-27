/** {@link Reseeded} {@link Plain} {@link Composed} */
import { ConvexError, type Value } from "convex/values";

import { compare } from "../../lib/compare";
import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../../lib/error";
import { ItemId } from "../../lib/itemid";
import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import { Writer as Bytes } from "../../lib/writer";
import type { Tie } from "../../sequence/chunk/tie";
import { type Kind, unnamedValue } from "../../sequence/schema";
import { Writer } from "../../sequence/writer";
import { Transport } from "../../server/transport";
import {
  type Address,
  type Bound,
  type Contained,
  type Correct,
  DOC,
  type Doc,
  type DocRef,
  type Effect,
  Engine,
  type Handed,
  type Lent,
  type Mode,
  type Original,
  type Ran,
  type Row,
  type Submitted,
  type Written,
} from "../engine";
import type { Id } from "../server";
import { Authors } from "./authors";
import { Dictionary } from "./dictionary";
import { Parts } from "./parts";
import { writerTie } from "./records";
import { Snapshot } from "./snapshot";
import { type Nested, State } from "./state";
import { type Fields, type Reads, housed } from "./store";
import { FIRST, digest, reseeded } from "./version";
import type { Composed, Plain, Diff } from "../../../../../docs/spec/fields/kinds.yaml";
import type { Assigned, Born, Floor } from "../../../../../docs/spec/fields/merge.yaml";
import type {
  Adopted,
  Bounded,
  Carried,
  Keeps,
  Hold,
  Named,
  Parted,
  Raw,
  Reseeded,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Indexed } from "../../../../../docs/spec/sync/peers.yaml";
import type { Cost } from "../../../../../docs/spec/principles.yaml";

/** {@link Indexed} */
export const PENDING = 2 ** 30;

/** docs/spec/fields/kinds.yaml, Diff */
const APART = 2 ** 32;

/** docs/spec/fields/log.yaml, Paged */
const BOUND: Bound = { bytes: 4096, chars: 4096, runs: 256 };

const EMPTY = DocumentSize.value("");

/** {@link Bounded} */
const sized = (value: Value): number => DocumentSize.value(value) - EMPTY;

const keyed = ({ address, tag, number }: DocRef): string =>
  `${address.join("\u0000")}\u0001${tag}\u0001${number ?? ""}`;

const chunked = (inc: number): DocRef => ({ address: [], tag: DOC.chunk, number: inc });

const HEAD: DocRef = { address: [], tag: DOC.head };

const same = (a: Uint8Array, b: Uint8Array): boolean =>
  a.length === b.length && a.every((byte, at) => b[at] === byte);

/** {@link Named} {@link Parted} */
const assembled = (
  bytes: (ref: DocRef) => Uint8Array | undefined,
  nested: readonly Address[],
  first: number | undefined,
): State => {
  const routed = (address: Address): Nested => {
    const router = bytes({ address, tag: DOC.router });
    if (router === undefined) throw new EmbeddedInvariantError("chunked: a field with no router");
    const directory = bytes({ address, tag: DOC.shelves });
    return { address: [...address], router, ...(directory === undefined ? {} : { directory }) };
  };
  const root = routed([]);
  const head = (first === undefined ? undefined : bytes(chunked(first))) ?? bytes(HEAD);
  const containers = nested.map(routed);
  const state = new State(root.router, root.directory, head, containers);
  return head === undefined || state.encode().length <= LIMITS.documentBytes / 2
    ? state
    : new State(root.router, root.directory, undefined, containers);
};

export type Control = Omit<Fields<"chunkHeads">, "state" | "parts" | "weight">;

export type Stored = Fields<"chunkHeads"> & { readonly _id: Id<"chunkHeads"> };

export interface Place {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
}

/** {@link Named}, {@link Reseeded} */
export interface Opened {
  readonly value: Value;
  readonly digest?: string | undefined;
  readonly stored?: Value;
}

/** {@link Named}, {@link Born} */
export interface First {
  readonly control: Control;
  readonly state: State;
  readonly docs: readonly Doc[];
}

/** {@link Adopted} */
export interface Adoption {
  readonly writer: Writer;
  readonly index: number;
  readonly digest: string;
  readonly value: Value;
  readonly edits: readonly Row[];
}

export interface Body {
  readonly number: number;
  readonly address: Address | undefined;
  readonly bytes: Uint8Array;
}

/** {@link Composed} {@link Parted} */
export interface Finish {
  readonly state: State;
  readonly written: readonly Body[];
  readonly deleted: readonly Omit<Body, "bytes">[];
  readonly left: readonly { readonly address: Address; readonly numbers: readonly number[] }[];
  readonly maps: readonly Body[];
  readonly entries: Written["entries"];
  readonly value: Value | undefined;
}

type Origin =
  | { readonly kind: "seeded"; readonly first: First }
  | { readonly kind: "stored"; readonly row: Value; readonly named: string | undefined };

/** {@link Born} {@link Raw} */
interface Adoptions {
  readonly kind: "held" | "raw";
  readonly chain: readonly Adoption[];
  readonly digest: string;
}

/** {@link Born} */
type By = Pick<Correct, "author" | "tie" | "born">;

interface Held {
  readonly ref: DocRef;
  readonly bytes: Uint8Array | null;
  readonly stored: Uint8Array | undefined;
  readonly bodied: boolean;
}

/** {@link Paged} */
type Stage =
  | { readonly kind: "open" }
  | { readonly kind: "finished"; readonly version: number; readonly finish: Finish };

export class Field {
  readonly #documents = new Map<string, Held>();
  /** {@link Parted} */
  readonly #listed = new Map<string, Address>();
  readonly #ties = new Map<number, Tie | undefined>();
  /** {@link Composed} */
  #work: Uint8Array | undefined;
  #pending: Stage = { kind: "open" };
  #took: Adoptions;
  #digested: { readonly value: Value; readonly digest: string } | undefined;
  #first: number | undefined;
  next: number;
  bytes: number;

  private constructor(
    readonly control: Control,
    readonly kind: Kind,
    private readonly store: Reads,
    private readonly origin: Origin,
    state: State,
  ) {
    this.next = control.next;
    this.bytes = control.bytes;
    this.#took = {
      kind: control.raw === true ? "raw" : "held",
      chain: [],
      digest: control.digest,
    };
    this.#state([], state.router, state.directory);
    for (const each of state.nested) {
      this.#listed.set(each.address.join("\u0000"), each.address);
      this.#state(each.address, each.router, each.directory);
    }
    if (state.head !== undefined) this.#hold(HEAD, state.head, state.head, false);
  }

  #state(address: Address, router: Uint8Array, shelves: Uint8Array | undefined): void {
    this.#hold({ address, tag: DOC.router }, router, router, false);
    if (shelves !== undefined) this.#hold({ address, tag: DOC.shelves }, shelves, shelves, false);
  }

  #hold(
    ref: DocRef,
    bytes: Uint8Array | null,
    stored: Uint8Array | undefined,
    bodied: boolean,
  ): void {
    this.#documents.set(keyed(ref), { ref, bytes, stored, bodied });
  }

  #bytes(ref: DocRef): Uint8Array | undefined {
    return this.#documents.get(keyed(ref))?.bytes ?? undefined;
  }

  /** {@link Parted} {@link Reseeded} */
  static async open(
    store: Reads,
    field: string,
    kind: Kind,
    row: Opened,
    read?: Fields<"chunkHeads"> | null,
  ): Promise<Field | undefined> {
    const control = read === undefined ? await store.head(field) : read;
    if (control === null) return undefined;
    const held = row.digest ?? digest(row.value);
    if (held !== control.digest) {
      const first = Field.first(control, kind, row.value, held, control);
      const reseeded = Field.seeded(store, first, kind, row.value);
      await reseeded.adopted(row.value);
      return reseeded;
    }
    const [rest = []] = control.parts === undefined ? [] : await store.parts(field, [0]);
    if (rest.length !== (control.parts ?? 0))
      throw new EmbeddedInvariantError("chunked: a control's state parts unstored");
    const origin: Origin = {
      kind: "stored",
      row: row.stored ?? row.value,
      named: typeof row.value === "string" ? row.value : undefined,
    };
    const state = State.decode(Parts.decode([{ chunk: control.state }, ...rest]));
    const opened = new Field(control, kind, store, origin, state);
    opened.#digested = { value: row.value, digest: held };
    return opened;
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
    const writers = Math.max(from?.writers ?? 0, ItemId.reserved(kind, value));
    const { held, next, seeded } = Engine.laid({
      kind,
      value,
      floor: from?.next ?? 0,
      bound: BOUND,
    });
    const documents = new Map(held.map(({ ref, bytes }) => [keyed(ref), bytes]));
    const root = held.find(({ ref }) => ref.address.length === 0 && ref.tag === DOC.chunk);
    const nested = held.filter(({ ref }) => ref.address.length > 0 && ref.tag === DOC.router);
    const state = assembled(
      (ref) => documents.get(keyed(ref)),
      nested.map(({ ref }) => ref.address),
      root?.ref.number,
    );
    return {
      control: {
        field: place.field,
        table: place.table,
        rowId: place.rowId,
        name: place.name,
        version,
        writers,
        adopted: writers,
        seed,
        ...(from?.row === undefined ? {} : { row: from.row }),
        ...(from?.last === undefined ? {} : { last: from.last }),
        ...(from === undefined ? {} : { seeded: version, floor: from.next }),
        digest: seeded === value ? seed : digest(seeded),
        next,
        bytes: sized(seeded),
      },
      state,
      docs: held,
    };
  }

  static seeded(this: void, store: Reads, first: First, kind: Kind, value: Value): Field {
    const origin: Origin = { kind: "seeded", first };
    const field = new Field(first.control, kind, store, origin, first.state);
    field.#documents.clear();
    for (const { ref, bytes } of first.docs) field.#hold(ref, bytes, undefined, false);
    field.#first = first.docs.find(
      ({ ref }) => ref.address.length === 0 && ref.tag === DOC.chunk,
    )?.ref.number;
    field.#digested = { value, digest: first.control.seed };
    return field;
  }

  /** {@link Assigned} */
  static named(this: void, kind: Kind, value: Value): Value {
    if (!unnamedValue(kind, value)) return value;
    try {
      return Engine.assigned(kind, value);
    } catch (error) {
      // {@link Raw}
      if (error instanceof EmbeddedInvalidArgumentError) return value;
      throw error;
    }
  }

  /** {@link Assigned} {@link Born} */
  static async #naming(
    this: void,
    kind: Kind,
    value: Value,
    adopted: number | undefined,
  ): Promise<Value> {
    if (!unnamedValue(kind, value)) return value;
    const place = { field: "", table: "", rowId: "", name: "" };
    const reads = new Snapshot(Snapshot.born("", 0n));
    const first = Field.first(place, kind, value);
    const at =
      adopted === undefined
        ? first
        : { ...first, control: { ...first.control, writers: adopted, adopted } };
    const field = Field.seeded(reads, at, kind, value);
    if ((await field.adopted(value)).length === 0) return value;
    await field.lay();
    return await field.render();
  }

  get field(): string {
    return this.control.field;
  }

  /** {@link Reseeded} */
  get first(): First | undefined {
    return this.origin.kind === "seeded" ? this.origin.first : undefined;
  }

  /** {@link Raw} */
  get raw(): boolean {
    return this.#took.kind === "raw";
  }

  /** {@link Born} */
  get chain(): readonly Adoption[] {
    return this.#took.chain;
  }

  get adopting(): boolean {
    return this.#took.chain.length > 0;
  }

  /** {@link Parted} */
  get state(): State {
    return assembled((ref) => this.#bytes(ref), [...this.#listed.values()], this.#first);
  }

  digest(value: Value, known?: string): string {
    if (this.#digested?.value !== value) this.#digested = { value, digest: known ?? digest(value) };
    return this.#digested.digest;
  }

  get #handed(): Handed {
    return {
      mapsAbsent: this.origin.kind === "seeded",
      docs: [...this.#documents.values()],
    };
  }

  /** {@link Cost} */
  async #run<T>(born: number, call: (handed: Handed) => Effect<T>): Promise<T> {
    const passed = new Map<string, Lent>();
    for (;;) {
      const { mapsAbsent, docs } = this.#handed;
      const effect = call({ mapsAbsent, docs: [...docs, ...passed.values()] });
      switch (effect.kind) {
        case "moved":
          return effect.value;
        case "unnamed":
          throw new ConvexError({ embeddedUnnamed: true });
        case "unread":
          await this.#tied(effect.writers);
          break;
        case "lacked":
          await this.#read(effect.docs, born, passed);
      }
    }
  }

  /** {@link Indexed} */
  async #tied(indexes: readonly number[]): Promise<void> {
    const dictionary = new Dictionary(this.store, this.field, this.control);
    for (const index of indexes) {
      if (this.#ties.has(index))
        throw new EmbeddedInvariantError(`chunked: the engine asked twice for a writer`);
      const writer = await dictionary.writer(index);
      this.#ties.set(index, writer === undefined ? undefined : writerTie(writer));
    }
  }

  /** {@link Cost} {@link Named} */
  async #read(lacked: readonly DocRef[], born: number, passed: Map<string, Lent>): Promise<void> {
    const bodies = new Map<string, { address: Address; numbers: DocRef[] }>();
    let below: ReadonlyMap<string, readonly Address[]> | undefined;
    for (const ref of lacked) {
      if (this.#documents.has(keyed(ref)) || passed.has(keyed(ref)))
        throw new EmbeddedInvariantError("chunked: the engine asked twice for a document");
      switch (ref.tag) {
        case DOC.born:
          passed.set(keyed(ref), { ref, bytes: await this.#bore(born) });
          break;
        case DOC.under:
          below ??= this.#below();
          passed.set(keyed(ref), {
            ref,
            bytes: Field.#addresses(below.get(ref.address.join("\u0000")) ?? []),
          });
          break;
        case DOC.map:
          this.#hold(ref, await this.#map(ref), undefined, false);
          break;
        case DOC.chunk:
        case DOC.ids:
        case DOC.slots:
        case DOC.values: {
          const at = ref.address.join("\u0000");
          const held = bodies.get(at) ?? { address: ref.address, numbers: [] };
          held.numbers.push(ref);
          bodies.set(at, held);
          break;
        }
        default:
          this.#hold(ref, null, undefined, false);
      }
    }
    if (this.origin.kind === "seeded") {
      for (const { numbers } of bodies.values())
        for (const ref of numbers) this.#hold(ref, null, undefined, false);
      return;
    }
    await this.#ahead(bodies);
    await Promise.all([...bodies.values()].map((each) => this.#parted(each)));
  }

  async #parted({ address, numbers }: { address: Address; numbers: DocRef[] }): Promise<void> {
    const incs = numbers.map(({ number }) => number ?? 0);
    const read = await this.store.parts(this.field, incs, housed(address));
    for (const [at, ref] of numbers.entries()) {
      const pieces = read[at] ?? [];
      const bytes = pieces.length === 0 ? null : Parts.decode(pieces);
      this.#hold(ref, bytes, bytes ?? undefined, bytes !== null);
    }
  }

  /** {@link Composed} {@link Cost} */
  async #ahead(lacked: ReadonlyMap<string, unknown>): Promise<void> {
    const items = [...this.#listed]
      .filter(([, address]) => housed(address) !== undefined)
      .sort(([a], [b]) => compare(a, b));
    const runs: Address[][] = [];
    let open: Address[] | undefined;
    for (const [at, address] of items)
      if (!lacked.has(at)) open = undefined;
      else if (open === undefined) runs.push((open = [address]));
      else open.push(address);
    if (runs.length > 0) await this.store.ahead(this.field, runs);
  }

  /** {@link Born} */
  async #bore(version: number): Promise<Uint8Array | null> {
    if (this.origin.kind === "seeded") return null;
    const { adopted } = this.control;
    const value = await Field.#naming(this.kind, this.origin.row, adopted);
    return Bytes.encode((out) => {
      out.u32(adopted ?? 0);
      out.u32(version);
      out.value(value);
    });
  }

  /** {@link Composed} {@link Cost} */
  #below(): ReadonlyMap<string, readonly Address[]> {
    const known = new Map(this.#listed);
    for (const { ref } of this.#documents.values())
      known.set(ref.address.join("\u0000"), ref.address);
    const below = new Map<string, Address[]>();
    for (const address of known.values())
      for (let at = 1; at < address.length; at++) {
        const above = address.slice(0, at).join("\u0000");
        const held = below.get(above);
        if (held === undefined) below.set(above, [address]);
        else held.push(address);
      }
    return below;
  }

  static #addresses(this: void, addresses: readonly Address[]): Uint8Array {
    return Bytes.encode((out) => {
      out.count(addresses.length);
      for (const address of addresses) {
        out.count(address.length);
        for (const key of address) out.str(key);
      }
    });
  }

  /** {@link Composed} {@link Reseeded} */
  async #map({ address, number = 0 }: DocRef): Promise<Uint8Array | null> {
    if (this.origin.kind === "seeded") return null;
    const doc = await this.store.map(this.field, number, housed(address));
    if (doc !== null) return new Uint8Array(doc.map);
    if (address.length === 0 && this.control.mapped?.collected !== undefined && number <= this.next)
      throw new ConvexError({ [Transport.REKEY]: true });
    return null;
  }

  /** {@link Hold} {@link Parted} */
  #apply({ headed, held, listed, gone, first }: Written): void {
    for (const { ref, bytes } of held) {
      const prior = this.#documents.get(keyed(ref));
      this.#hold(ref, bytes, prior?.stored, prior?.bodied ?? false);
    }
    for (const [address, stands] of listed) {
      if (address.length === 0) continue;
      if (stands) this.#listed.set(address.join("\u0000"), address);
      else this.#listed.delete(address.join("\u0000"));
    }
    if (gone.length > 0) this.#free(gone);
    if (first !== undefined) this.#first = first;
    const head = this.#documents.get(keyed(HEAD));
    if (head === undefined || headed === undefined) return;
    const ref = chunked(headed);
    const chunk = this.#documents.get(keyed(ref));
    this.#hold(ref, chunk === undefined ? head.bytes : chunk.bytes, head.stored, false);
    this.#documents.delete(keyed(HEAD));
  }

  /** {@link Composed} {@link Cost} */
  #free(gone: Written["gone"]): void {
    const freed = new Set(gone.map(({ address }) => address.join("\u0000")));
    const under = (address: Address): boolean =>
      address.some((_, at) => freed.has(address.slice(0, at + 1).join("\u0000")));
    for (const [key, { ref }] of this.#documents)
      if (under(ref.address)) this.#documents.delete(key);
    for (const [key, address] of this.#listed) if (under(address)) this.#listed.delete(key);
  }

  /** {@link Bounded} {@link Keeps} {@link Paged} */
  async write(
    records: readonly Submitted[],
    version?: number,
    opened?: Value,
  ): Promise<{ readonly records: readonly Ran[]; readonly value: Value | undefined }> {
    if (this.#pending.kind !== "open")
      throw new EmbeddedInvariantError("chunked: a record past a finish not yet written");
    /** {@link Named} */
    const spliced =
      opened === undefined || this.#work !== undefined || this.raw || this.adopting
        ? undefined
        : { value: await Field.#naming(this.kind, opened, this.control.adopted) };
    const written = await this.#run(this.control.version.counter + 1, (handed) =>
      Engine.write({
        kind: this.kind,
        named: this.#named,
        floor: this.control.floor ?? 0,
        bytes: this.bytes,
        bound: BOUND,
        finish: version === undefined ? undefined : { version, next: this.next },
        opened: spliced,
        work: this.#work,
        records,
        ties: this.#ties,
        handed,
      }),
    );
    this.#work = written.work;
    this.#apply(written);
    for (const ran of written.records) if (ran.refused === undefined) this.bytes = ran.bytes;
    const value =
      opened === undefined ? undefined : (written.rendered?.value ?? (await this.spliced(opened)));
    if (value !== undefined) this.bytes = sized(value);
    if (version !== undefined && written.records.every(({ refused }) => refused === undefined))
      this.#pending = {
        kind: "finished",
        version,
        finish: { ...this.#finished(written), value },
      };
    return { records: written.records, value };
  }

  get #named(): string | undefined {
    return this.origin.kind === "stored" ? this.origin.named : undefined;
  }

  /** {@link Composed} {@link Parted} */
  #finished({ put, out, gone, next, first, entries }: Written): Omit<Finish, "value"> {
    this.next = next;
    const state = this.state;
    const inline = state.head !== undefined;
    const written: Body[] = [];
    const maps: Body[] = [];
    const deleted: Omit<Body, "bytes">[] = out.map(({ address, number = 0 }) => ({
      number,
      address: housed(address),
    }));
    for (const ref of put) {
      const bytes = this.#bytes(ref);
      if (bytes === undefined)
        throw new EmbeddedInvariantError("chunked: a put document the engine did not hold");
      const body = { number: ref.number ?? 0, address: housed(ref.address), bytes };
      if (ref.tag === DOC.map) maps.push(body);
      else if (!(inline && body.address === undefined && ref.number === first)) {
        written.push(body);
        this.#hold(ref, bytes, bytes, true);
      }
    }
    for (const ref of out) this.#hold(ref, null, undefined, false);
    if (first !== undefined) this.#head(first, inline, { written, deleted });
    const left = gone.map(({ address, docs }) => ({
      address,
      numbers: docs.map(({ number = 0 }) => number),
    }));
    return { state, written, deleted, left, maps, entries };
  }

  /** {@link Named} {@link Parted} */
  #head(
    first: number,
    inline: boolean,
    { written, deleted }: { written: Body[]; deleted: Omit<Body, "bytes">[] },
  ): void {
    const ref = chunked(first);
    const head = this.#documents.get(keyed(ref)) ?? this.#documents.get(keyed(HEAD));
    if (head === undefined || head.bytes === null) return;
    if (inline) {
      if (head.bodied) deleted.push({ number: first, address: undefined });
      this.#hold(head.ref, head.bytes, head.stored, false);
      return;
    }
    if (head.bodied || written.some((each) => each.address === undefined && each.number === first))
      return;
    written.push({ number: first, address: undefined, bytes: head.bytes });
    this.#hold(ref, head.bytes, head.bytes, true);
    this.#documents.delete(keyed(HEAD));
  }

  /** {@link Composed} {@link Paged} */
  async finish(version: number, opened?: Value): Promise<Finish> {
    if (this.#pending.kind === "open") await this.write([], version, opened);
    const pending = this.#pending;
    if (pending.kind !== "finished" || pending.version !== version)
      throw new EmbeddedInvariantError("chunked: a finish computed at another version");
    this.#pending = { kind: "open" };
    return pending.finish;
  }

  /** {@link Born}, {@link Reseeded} */
  async lay(): Promise<void> {
    if (this.origin.kind === "seeded" && this.adopting)
      await this.finish(this.control.version.counter);
  }

  async render(): Promise<Value> {
    const [value] = await this.#rendered({ kind: "whole" });
    if (value === undefined)
      throw new EmbeddedInvariantError("chunked: the engine rendered no value");
    return value;
  }

  /** {@link Named} {@link Cost} */
  async #rendered(mode: Mode): Promise<Value[]> {
    /** docs/spec/fields/conflicts.yaml, Retracted */
    const itemed = new Set<string>();
    for (const { ref } of this.#documents.values())
      if (ref.tag === DOC.ids) itemed.add(ref.address.join("\u0000"));
    const originals: Original[] = [];
    for (const { ref, bytes, stored } of this.#documents.values()) {
      const inc = ref.tag === DOC.head ? this.#first : ref.number;
      if ((ref.tag !== DOC.chunk && ref.tag !== DOC.head) || inc === undefined) continue;
      if (bytes === null || (stored !== undefined && same(bytes, stored))) continue;
      if (itemed.has(ref.address.join("\u0000")))
        originals.push({ address: ref.address, inc, bytes: stored });
    }
    return await this.#run(this.control.version.counter + 1, (handed) =>
      Engine.render({
        kind: this.kind,
        named: this.#named,
        floor: this.control.floor ?? 0,
        mode,
        originals,
        handed,
      }),
    );
  }

  async spliced(opened: Value): Promise<Value> {
    if (this.raw) return opened;
    if (this.adopting) return await this.render();
    const value = await Field.#naming(this.kind, opened, this.control.adopted);
    const [spliced = value] = await this.#rendered({ kind: "spliced", opened: value });
    return spliced;
  }

  async value(old: Value): Promise<Value> {
    const value = await this.spliced(old);
    this.bytes = sized(value);
    return value;
  }

  /** {@link Diff} {@link Born} */
  async diff(written: Value, own: number, tie: Tie, counter: { next: number }): Promise<Row[]> {
    const by = { author: { deployment: false, own }, tie, born: false };
    return await this.#corrected(written, by, counter, undefined);
  }

  /** {@link Diff} */
  async correction(
    opened: Value,
    written: Value,
    author: { readonly deployment: boolean; readonly own: number },
    tie: Tie,
    counter: { next: number },
  ): Promise<Row[]> {
    const value = await Field.#naming(this.kind, opened, this.control.adopted);
    const shown = await this.#rendered({
      kind: "shown",
      opened: value,
      whole: this.adopting,
      raw: this.raw,
    });
    return await this.#corrected(written, { author, tie, born: false }, counter, shown);
  }

  /** {@link Diff} {@link Cost} */
  async #corrected(
    written: Value,
    by: By,
    counter: { next: number },
    shown: readonly Value[] | undefined,
  ): Promise<Row[]> {
    const corrected = await this.#run(this.control.version.counter + 1, (handed) =>
      Engine.correct({
        kind: this.kind,
        named: this.#named,
        floor: this.control.floor ?? 0,
        ...by,
        counter: counter.next,
        written,
        shown,
        handed,
      }),
    );
    counter.next = corrected.counter;
    return [...corrected.rows];
  }

  /** {@link Born} {@link Indexed} {@link Raw} */
  async #derived(
    value: Value,
    held: string,
    own: number,
  ): Promise<{ readonly writer: Writer; readonly edits: readonly Row[] } | undefined> {
    const authors = new Authors(this.field);
    /** docs/spec/fields/merge.yaml, Born */
    const born = this.origin.kind === "seeded" && this.chain.length === 0;
    const judge = born ? "born" : "adopt";
    for (let again = 0; ; again++) {
      const writer = authors.adopt(this.control.version, held, again);
      const edits = await this.#taken(value, { author: { deployment: false, own }, born }, writer);
      if (edits === undefined) return undefined;
      const [ran] = (await this.write([{ edits, own, tie: writer.tie, judge }])).records;
      if (ran?.refused?.kind !== "collided") return { writer, edits };
    }
  }

  /** {@link Raw} {@link Born} */
  async #taken(value: Value, by: Omit<By, "tie">, { tie }: Writer): Promise<Row[] | undefined> {
    try {
      return await this.#corrected(value, { ...by, tie }, { next: APART }, undefined);
    } catch (error) {
      if (error instanceof EmbeddedInvalidArgumentError) return undefined;
      throw error;
    }
  }

  /** {@link Born}, {@link Reseeded}, {@link Raw}, {@link Carried} */
  async adopted(value: Value, index?: number): Promise<readonly Row[]> {
    const held = this.digest(value);
    if (this.#took.digest === held) return [];
    this.bytes = sized(value);
    const own = index ?? this.control.writers + this.chain.length;
    const derived = await this.#derived(value, held, own);
    const { chain } = this.#took;
    if (derived === undefined) {
      this.#took = { kind: "raw", chain, digest: held };
      return [];
    }
    this.#ties.set(own, derived.writer.tie);
    const adoption = { ...derived, index: own, digest: held, value };
    this.#took = { kind: "held", chain: [...chain, adoption], digest: held };
    return derived.edits;
  }

  /** {@link Floor} {@link Abreast} */
  async listed(since: number, whole: boolean): Promise<Contained[]> {
    return await this.#run(this.control.version.counter, (handed) =>
      Engine.listed({
        kind: this.kind,
        named: this.#named,
        floor: this.control.floor ?? 0,
        since,
        only: whole ? undefined : [[], ...this.#listed.values()],
        work: this.#work,
        handed,
      }),
    );
  }
}
