/** {@link Born} {@link Prepared} {@link Versioned} {@link Flipped} */
import { ConvexError, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import type { Rank } from "../../sequence/chunk/rank";
import { type Kind, unnamedValue } from "../../sequence/schema";
import { type Address, DOC, Engine, type Ran, type Submitted } from "../engine";
import type { Doc } from "../server";
import { type Finish, type First, Field, type Opened, type Stored } from "./field";
import { Authors } from "./authors";
import { Dictionary, type Entry, type Last } from "./dictionary";
import { type Logged, Records, writerTie } from "./records";
import { Imprint } from "./imprint";
import { Bodies } from "./bodies";
import { Folds, type Landed } from "./folds";
import { type Fields, type Patch, type Store, housed, stored } from "./store";
import { FIRST, type Pair, type Version, sameVersion, unseeded } from "./version";
import type {
  Flipped,
  Hold,
  Issued,
  Named,
  Parted,
  Prepared,
  Raw,
  Repointed,
  Reseeded,
  Settled,
} from "../../../../../docs/spec/fields/log.yaml";
import type {
  Born,
  Floor,
  Last as LastLaw,
  Versioned,
  Cut,
} from "../../../../../docs/spec/fields/merge.yaml";
import type { Ranged } from "../../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Folded, Indexed, Placed } from "../../../../../docs/spec/sync/peers.yaml";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";

/** {@link Flipped} */
export const FLIPS = {
  held: "EMBEDDED_INVARIANT",
  /** docs/spec/fields/log.yaml, Outrun */
  seed: "EMBEDDED_REJECTED",
  bound: "EMBEDDED_INADMISSIBLE",
  /** {@link Raw} */
  raw: "EMBEDDED_REJECTED",
  /** {@link Settled} */
  invariant: "EMBEDDED_INVARIANT",
} as const;

interface Writer {
  readonly writer: string;
  readonly index: number;
  readonly sent: boolean;
  readonly taken: readonly Submitted[];
}

export interface Asked {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly kind: Kind;
  readonly value: Value;
  /** {@link Hold} */
  readonly stands?: Value;
  readonly rest: number;
  readonly entry?: Version;
  /** {@link Hold} */
  readonly own?: readonly Owned[];
  /** {@link Hold} */
  readonly read?: Value;
  /** {@link Hold} */
  readonly digest?: string;
  /** {@link Hold} */
  readonly viewed?: number;
  /** {@link Hold} */
  readonly moved?: true;
  /** {@link Hold} */
  readonly named?: Entry & { readonly writer: string; readonly version: Version };
}

/** {@link Hold} */
export interface Owned {
  readonly writer: string;
  readonly records: ArrayBuffer;
  /** {@link Issued} */
  readonly sent?: { readonly seed: string; readonly rows: ArrayBuffer }[];
  readonly seed?: string;
  readonly pair?: Pair;
  readonly principal?: string;
  /** docs/spec/fields/hosted.yaml, Counter */
  readonly counter?: number;
}

export type Answer =
  | { readonly kind: "idle" }
  | {
      readonly kind: "folded";
      readonly value: Value;
      readonly version: Version;
      /** docs/spec/fields/merge.yaml, Versioned */
      readonly shown: boolean;
      /** docs/spec/fields/merge.yaml, Versioned */
      readonly entered: boolean;
    };

interface Given {
  n: number;
  floored: boolean;
}

/** {@link Folded} */
export interface Roomed {
  ranks(
    writer: string,
    counters: readonly number[],
    room: string,
  ): Promise<ReadonlyMap<number, { readonly rank: Rank; readonly bytes: ArrayBuffer }>>;
}

/** {@link Folded} */
export interface Taken {
  readonly writer: string;
  readonly counter: number;
  readonly reference?: ArrayBuffer;
}

type Mapped = NonNullable<Stored["mapped"]>;

/** {@link Floor} */
interface Unclosed {
  readonly field: Field;
  readonly stored: Stored | null;
  readonly control: Omit<Fields<"chunkHeads">, "weight">;
  readonly patch: Pick<
    Fields<"chunkHeads">,
    | "version"
    | "digest"
    | "state"
    | "parts"
    | "raw"
    | "next"
    | "writers"
    | "bytes"
    | "weight"
    | "folds"
    | "last"
    | "hosted"
  > &
    Patch<"chunkHeads">;
  readonly mapped: Mapped | undefined;
}

/** {@link Ranged} */

export class Folder {
  /** {@link Holding} */
  #wrote: { readonly digest: string; readonly handed: string } | undefined;
  /** {@link Ranged} */
  #unclosed: Unclosed | undefined;
  /** {@link Floor} */
  #maps = 0;
  /** docs/spec/sync/peers.yaml, Folded */
  readonly #taken: Taken[] = [];
  /** {@link Indexed} */
  readonly #entries = new Map<string, Entry>();
  #head: { readonly last?: Last; readonly hosted?: Fields<"chunkHeads">["hosted"] } | null = null;
  /** docs/spec/fields/hosted.yaml, Counter */
  #hosted: Fields<"chunkHeads">["hosted"];
  readonly #landed: Landed[] = [];
  /** {@link Floor} */
  #mapped: { weight: number; least: number } | undefined;

  constructor(
    private readonly store: Store,
    private readonly rooms?: { readonly order: Roomed; readonly room: string },
  ) {}

  /** docs/spec/sync/peers.yaml, Folded */
  get taken(): readonly Taken[] {
    return this.#taken;
  }

  /** {@link Cut} */
  named(writer: string): number | undefined {
    return this.#entries.get(writer)?.index;
  }

  /** {@link Holding} */
  unmoved(seated?: string): boolean {
    return this.#wrote !== undefined && this.#wrote.digest === (seated ?? this.#wrote.handed);
  }

  /** {@link Hold} */
  static kept(
    this: void,
    { value: _, ...folded }: Extract<Answer, { kind: "folded" }>,
  ): Omit<Extract<Answer, { kind: "folded" }>, "value"> {
    return folded;
  }

  /** {@link Indexed} */
  async #entry(field: string, writer: string): Promise<Entry | undefined> {
    const held = this.#entries.get(writer);
    if (held !== undefined) return held;
    const read = await new Dictionary(this.store, field, this.#head).read(writer);
    if (read !== undefined) this.#entries.set(writer, read);
    return read;
  }

  /** {@link Indexed} */
  async #index(field: Field, writer: string, given: Given, adoption = false): Promise<number> {
    const held = await this.#entry(field.field, writer);
    if (held !== undefined) return held.index;
    if (!adoption && !given.floored) {
      given.n = Math.max(given.n, await this.store.floor());
      given.floored = true;
    }
    const entry: Entry = { index: given.n++ };
    this.#entries.set(
      writer,
      Authors.deployed(writer) ? await this.#file(field, writer, entry) : entry,
    );
    return entry.index;
  }

  /** {@link Indexed} */
  async #file(field: Field, writer: string, { name, ...entry }: Entry): Promise<Entry> {
    if (name !== undefined) {
      const { folded, corrected } = entry;
      await this.store.patch("chunkNames", name, {
        folded,
        ...(corrected === undefined ? {} : { corrected }),
      });
      return { name, ...entry };
    }
    const { rowId } = field.control;
    const doc = { field: field.field, rowId, writer, ...entry };
    return { name: await this.store.insert("chunkNames", doc), ...entry };
  }

  /** {@link Placed} {@link Indexed} */
  async #feed(field: Field, writer: string, counter: number): Promise<void> {
    if (Authors.deployed(writer)) return;
    const last = this.#head?.last;
    if (last !== undefined && last.writer !== writer) {
      const { writer: displaced, ...entry } = last;
      this.#entries.set(displaced, await this.#file(field, displaced, entry));
    }
    const { index, name, folded, corrected } =
      last?.writer === writer ? last : ((await this.#entry(field.field, writer)) ?? {});
    if (index === undefined) throw new EmbeddedInvariantError("chunked: a folded writer unindexed");
    this.#head = {
      ...this.#head,
      last: {
        writer,
        index,
        folded: Math.max(folded ?? counter, counter),
        ...(name === undefined ? {} : { name }),
        ...(corrected === undefined ? {} : { corrected }),
      },
    };
  }

  /** {@link Born} */
  async #start(
    asked: Asked,
    value: Value,
    bodies: Bodies,
    seed?: string,
  ): Promise<{ control: Omit<Fields<"chunkHeads">, "weight">; field: Field }> {
    const first = Field.first(asked, asked.kind, value, seed);
    const control = { ...first.control, ...bodies.state(first.state.encode(), undefined) };
    await this.#lay(first, asked.field);
    return { control, field: Field.seeded(this.store, first, asked.kind, value) };
  }

  /** {@link Named} */
  async #lay(first: First, field: string): Promise<void> {
    const generation = first.control.seeded?.nonce;
    for (const { ref, bytes } of first.docs) {
      const { tag, number: inc } = ref;
      if (tag !== DOC.map || inc === undefined) continue;
      await this.#insert(field, generation, housed(ref.address), inc, {
        version: first.control.version.counter,
        bytes,
      });
    }
  }

  /** {@link Composed} {@link Floor} */
  async #insert(
    field: string,
    generation: string | undefined,
    address: Address | undefined,
    inc: number,
    { version, bytes }: { readonly version: number; readonly bytes: Uint8Array },
  ): Promise<void> {
    await this.store.insert("chunkMaps", {
      field,
      ...(generation === undefined ? {} : { generation }),
      ...(address === undefined ? {} : { address: [...address] }),
      inc,
      version,
      map: stored(bytes),
    });
    if (address === undefined) this.#map(inc, bytes.byteLength);
  }

  /** {@link Floor} */
  #map(inc: number, bytes: number): void {
    this.#maps += 1;
    this.#mapped = {
      weight: (this.#mapped?.weight ?? 0) + bytes,
      least: Math.min(this.#mapped?.least ?? inc, inc),
    };
  }

  /** {@link Floor} */
  #carried(prior: Mapped | undefined): Mapped | undefined {
    const added = this.#mapped;
    if (added === undefined) return prior;
    return {
      weight: (prior?.weight ?? 0) + added.weight,
      least: Math.min(prior?.least ?? added.least, added.least),
      collected: prior?.collected,
    };
  }

  /** {@link Floor} */
  static async close(this: void, folders: readonly Folder[]): Promise<void> {
    for (const folder of folders) {
      const unclosed = folder.#unclosed;
      if (unclosed === undefined) continue;
      const { field, mapped, patch } = unclosed;
      const left = await folder.#retire({
        field: field.field,
        mapped,
        weight: patch.weight,
        version: patch.version,
      });
      await folder.#close(unclosed, left.mapped, left.retired);
      folder.#unclosed = undefined;
    }
  }

  /** {@link Floor} */
  async #close(
    { stored, control, patch }: Unclosed,
    mapped: Mapped | undefined,
    retired: boolean,
  ): Promise<void> {
    const written = { ...patch, ...(retired ? { folds: undefined } : {}), mapped };
    if (stored === null) await this.store.insert("chunkHeads", { ...control, ...written });
    else await this.store.patch("chunkHeads", stored._id, written);
  }

  /** {@link Floor} */
  async #retire({
    field,
    mapped,
    weight,
    version,
  }: {
    field: string;
    mapped: Mapped | undefined;
    weight: number;
    version: Version;
  }): Promise<{ mapped: Mapped | undefined; retired: boolean }> {
    if (mapped === undefined || mapped.weight <= weight) return { mapped, retired: false };
    const gone: Doc<"chunkMaps">[] = [];
    let left = mapped.weight;
    let next: number | undefined;
    for await (const doc of this.store.retiring(field, mapped.least)) {
      if (left <= weight || doc.version === version.counter || gone.length > this.#maps) {
        next = doc.inc;
        break;
      }
      gone.push(doc);
      left -= doc.map.byteLength;
    }
    let { collected } = mapped;
    for (const doc of gone) {
      await this.store.delete("chunkMaps", doc._id);
      collected = Math.max(collected ?? doc.version, doc.version);
    }
    return { mapped: { weight: left, least: next, collected }, retired: gone.length > 0 };
  }

  /** {@link Settled} */
  async run(asked: Asked, read?: Stored | null): Promise<Answer> {
    const answer = await this.fold(asked, read);
    await Folder.close([this]);
    return answer;
  }

  /** {@link Settled} {@link Raw} {@link Reseeded} {@link Ranged} */
  async fold(asked: Asked, read?: Stored | null): Promise<Answer> {
    const stored = read === undefined ? await this.store.head(asked.field) : read;
    const born = stored === null;
    if (asked.named !== undefined && sameVersion(asked.named.version, FIRST))
      throw new EmbeddedInvariantError("chunked: a dictionary index taken at the first version");
    if (
      stored !== null &&
      asked.named !== undefined &&
      sameVersion(stored.version, asked.named.version)
    )
      this.#entries.set(asked.named.writer, asked.named);
    this.#head = stored;
    const bodies = new Bodies(this.store, asked.field, stored?.seeded?.nonce, born);
    const own = asked.own ?? [];
    let opened: { control: Omit<Fields<"chunkHeads">, "weight">; field: Field | undefined };
    if (stored === null) {
      if (own.length === 0) return { kind: "idle" };
      opened = await this.#start(asked, asked.read ?? asked.value, bodies, asked.digest);
    } else {
      const read =
        asked.read !== undefined &&
        (asked.viewed === undefined || asked.viewed === stored.version.counter)
          ? asked.read
          : asked.value;
      const row: Opened =
        read === (asked.read ?? asked.value)
          ? { value: read, digest: asked.digest, stored: asked.value }
          : { value: read };
      opened = {
        control: stored,
        field: await Field.open(this.store, asked.field, asked.kind, row, stored),
      };
    }
    const { control, field } = opened;
    if (field === undefined) throw new EmbeddedInvariantError("chunked: a control unread");
    const given: Given = { n: field.control.writers, floored: false };
    const counter = field.control.version.counter + 1;
    const from =
      asked.read !== undefined &&
      (stored === null || asked.viewed === undefined || asked.viewed === control.version.counter)
        ? asked.read
        : asked.value;
    if (from === (asked.read ?? asked.value)) field.digest(from, asked.digest);
    await field.adopted(from);
    const laid = unnamedValue(field.kind, from) ? field.digest(await field.value(from)) : undefined;
    const first = stored === null ? undefined : field.first;
    let weight = stored === null ? 0 : stored.weight - stored.state.byteLength;
    if (stored !== null && first !== undefined) {
      // docs/spec/fields/log.yaml, Reseeded
      await this.store.free(asked.field, stored.seeded?.nonce);
      bodies.reseed(first.control.seeded?.nonce);
      weight = 0;
      await this.#lay(first, asked.field);
    }
    const chain = field.chain;
    for (const adoption of chain)
      if ((await this.#index(field, adoption.writer.hex, given, true)) !== adoption.index)
        throw new EmbeddedInvariantError("chunked: an adoption's index given apart");
    let changed = first !== undefined || (field.raw && field.digest(from) !== control.digest);
    if (chain.length > 0) {
      await this.#write(field, await field.finish(counter), bodies, counter);
      changed = true;
    }
    const bound = LIMITS.documentBytes - asked.rest;
    let row = from;
    let sent: { readonly records: NonNullable<Owned["sent"]>; readonly index: number } | undefined;
    if (own.length > 0) {
      const past =
        asked.moved !== true
          ? []
          : from === asked.value
            ? born
              ? []
              : chain.map((adoption) => Folder.#ordered(field.kind, adoption))
            : await this.#past(field, asked.value, given);
      const [only, ...more] = own;
      const owners: Writer[] = [];
      for (const owned of own) owners.push(await this.#own(field, owned, given, bound));
      const submitted = owners.flatMap(({ taken }) => taken);
      submitted.push(...past.filter(({ edits }) => edits.length > 0));
      if (past.length > 0 && from !== asked.value) row = asked.value;
      const recorded =
        submitted.length === 0 ? [] : (await field.write(submitted, counter, row)).records;
      let at = 0;
      for (const owner of owners) {
        const index = this.#settled(owner, recorded.slice(at, (at += owner.taken.length)));
        if (
          index !== undefined &&
          only?.sent !== undefined &&
          more.length === 0 &&
          past.length === 0 &&
          chain.length === 0 &&
          first === undefined &&
          !field.raw
        )
          sent = { records: only.sent, index };
      }
      changed = true;
    }
    const outside = !sameVersion(asked.entry, control.row);
    if (!changed && !outside) {
      if (stored === null)
        await this.store.insert("chunkHeads", {
          ...control,
          weight: (await bodies.flush()) + control.state.byteLength,
          ...(this.#mapped === undefined ? {} : { mapped: this.#mapped }),
        });
      return { kind: "idle" };
    }
    const finished = await field.finish(counter, row);
    const { value = row, entries, maps } = finished;
    const [keyed] = sent?.records ?? [];
    const version: Version = {
      counter,
      nonce:
        sent === undefined ||
        keyed === undefined ||
        field.kind.kind !== "text" ||
        maps.length > 0 ||
        field.next !== control.next
          ? this.store.nonce()
          : new Imprint(keyed.seed).version(
              control.version,
              sent.index,
              sent.records.map(({ rows }) => rows),
              Folds.entries(entries),
            ),
    };
    const handed = field.digest(asked.value);
    const digested = field.digest(value);
    const named = !outside && digested === laid;
    const stands = asked.stands === undefined ? handed : field.digest(asked.stands);
    const shown = outside || (digested !== stands && !(named && stands === handed));
    const entered = shown || stored !== null;
    await this.#write(field, finished, bodies, counter);
    const state = bodies.state(finished.state.encode(), control.parts);
    weight += (await bodies.flush()) + state.state.byteLength;
    const starting = sameVersion(control.version, FIRST);
    const followed = (starting || chain.length === 0) && !field.raw && field.next === control.next;
    const mapped = this.#carried(
      stored === null || first !== undefined ? undefined : stored.mapped,
    );
    const digest = named ? handed : digested;
    const patch: Unclosed["patch"] = {
      version,
      ...(entered ? { row: version, at: this.store.commit } : {}),
      digest,
      state: state.state,
      parts: state.parts,
      raw: field.raw ? (true as const) : undefined,
      next: field.next,
      writers: given.n,
      bytes: field.bytes,
      weight,
      last: this.#head?.last,
      ...(this.#hosted === undefined ? {} : { hosted: this.#hosted }),
      ...(first === undefined
        ? {}
        : {
            seed: field.control.seed,
            seeded: field.control.seeded,
            floor: field.control.floor,
            adopted: field.control.adopted,
          }),
    };
    const head = { ...control, ...patch, folds: new ArrayBuffer(0), mapped };
    const folds = !followed
      ? undefined
      : Folds.decode(control).keep(
          {
            digest: starting ? field.digest(from) : control.digest,
            landed: this.#landed,
          },
          {
            weight: state.state.byteLength,
            room: LIMITS.documentBytes - DocumentSize.measure(head, LIMITS.longestId),
          },
        );
    const unclosed: Unclosed = {
      field,
      stored,
      control,
      mapped,
      patch: { ...patch, folds },
    };
    // docs/spec/fields/log.yaml, Reseeded
    if (
      first !== undefined ||
      mapped === undefined ||
      mapped.weight <= weight ||
      field.kind.kind !== "text"
    )
      await this.#close(unclosed, mapped, false);
    else this.#unclosed = unclosed;
    this.#wrote = { digest, handed };
    return {
      kind: "folded",
      value,
      version,
      shown,
      entered,
    };
  }

  /** {@link Hold} */
  async #past(field: Field, value: Value, given: Given): Promise<Submitted[]> {
    const late = field.chain.length;
    await field.adopted(value, given.n);
    const out = [];
    for (const adoption of field.chain.slice(late)) {
      if ((await this.#index(field, adoption.writer.hex, given, true)) !== adoption.index)
        throw new EmbeddedInvariantError("chunked: an adoption's index given apart");
      out.push(Folder.#ordered(field.kind, adoption));
    }
    return out;
  }

  /** {@link Hold} */
  async #own(field: Field, row: Owned, given: Given, bound: number): Promise<Writer> {
    if (
      unseeded(row.pair?.control, field.control.seeded) ||
      (row.seed !== undefined && row.seed !== field.control.seed)
    )
      throw new ConvexError({ embeddedRekey: true });
    if (field.raw) throw new ConvexError({ code: FLIPS.raw });
    const records = Records.decode(row.records).records;
    const own = await this.#index(field, row.writer, given);
    if (row.counter !== undefined) this.#hosted = { counter: row.counter, index: own };
    const rooms = await this.#rooms(row.writer, records);
    const tie = writerTie(row.writer);
    let sent = records.length > 0 && row.sent?.length === records.length;
    const taken: Submitted[] = [];
    for (const record of records) {
      this.#taken.push(Folder.#took(row.writer, record.record, rooms));
      await this.#feed(field, row.writer, record.counter);
      sent &&= record.retracted !== true && record.correction === undefined;
      if (record.retracted === true) continue;
      const edits = Records.folded(record);
      const rank = rooms?.get(record.record)?.rank;
      taken.push({ edits, own, tie, rank, judge: "held", limit: bound });
    }
    this.#turned(field, { writer: row.writer, own, records });
    return { writer: row.writer, index: own, sent, taken };
  }

  /** docs/spec/fields/merge.yaml, Turn */
  #turned(
    { kind, control }: Field,
    { writer, own, records }: { writer: string; own: number; records: readonly Logged[] },
  ): void {
    const last = this.#head?.last;
    if (last?.writer !== writer) return;
    const tie = writerTie(writer);
    const turned = records.some(
      ({ correction, retracted, ops }) =>
        correction !== undefined ||
        (retracted === true && Engine.rows({ kind, own, tie, rows: ops }).any),
    );
    const corrected = control.version.counter + 1;
    if (turned) this.#head = { ...this.#head, last: { ...last, corrected } };
  }

  /** {@link Hold} {@link Flipped} */
  #settled({ writer, index, sent, taken }: Writer, recorded: readonly Ran[]): number | undefined {
    let landed = sent;
    for (const [at, { edits }] of taken.entries()) {
      const ran = recorded[at];
      if (ran === undefined) throw new EmbeddedInvariantError("chunked: a record with no outcome");
      if (ran.refused?.kind === "held") throw new ConvexError({ code: FLIPS.held });
      if (ran.refused?.kind === "over") throw new ConvexError({ code: FLIPS.bound });
      if (edits.length === 0) continue;
      landed &&= ran.landed;
      this.#landed.push({ writer, index, ops: ran.rows });
    }
    return landed ? index : undefined;
  }

  /** {@link Folded} */
  static #took(
    this: void,
    writer: string,
    counter: number,
    rooms: Awaited<ReturnType<Roomed["ranks"]>> | undefined,
  ): Taken {
    const bytes = rooms?.get(counter)?.bytes;
    return { writer, counter, ...(bytes === undefined ? {} : { reference: bytes }) };
  }

  /** {@link Folded} */
  async #rooms(
    writer: string,
    records: readonly Logged[],
  ): Promise<Awaited<ReturnType<Roomed["ranks"]>> | undefined> {
    if (this.rooms === undefined || records.length === 0) return undefined;
    return await this.rooms.order.ranks(
      writer,
      records.map(({ record }) => record),
      this.rooms.room,
    );
  }

  /** {@link LastLaw} */
  static #ordered(
    this: void,
    kind: Kind,
    { index, writer, edits }: Field["chain"][number],
  ): Submitted {
    const { tie } = writer;
    const { ordered } = Engine.rows({ kind, own: index, tie, rows: edits });
    return { edits: ordered, own: index, tie, judge: "bytes" };
  }

  /** {@link Parted} {@link Repointed} {@link Composed} */
  async #write(field: Field, finish: Finish, bodies: Bodies, counter: number): Promise<void> {
    const name = field.field;
    const generation = field.control.seeded?.nonce;
    for (const { number, address, bytes } of finish.written) bodies.write(number, bytes, address);
    for (const { number, address } of finish.deleted) bodies.delete(number, address);
    for (const { number, address, bytes } of finish.maps)
      await this.#insert(name, generation, address, number, { version: counter, bytes });
    const freed: Address[] = [];
    for (const { address, numbers } of finish.left) {
      for (const number of numbers) bodies.leave(number, address);
      if (numbers.length > 0) freed.push(address);
    }
    if (freed.length > 0) await this.store.free(name, generation, freed);
  }
}
