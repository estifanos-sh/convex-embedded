/** {@link Born} {@link Prepared} {@link Versioned} {@link Flipped} */
import { ConvexError, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Usage } from "../../lib/limit";
import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import { Meter } from "../meter";
import { Hex } from "../../lib/hex";
import { Writer as Bytes } from "../../lib/writer";
import type { Edited } from "../../sequence/chunk/fold";
import type { Op } from "../../sequence/chunk/op";
import type { Rank } from "../../sequence/chunk/rank";
import { type Kind, unnamedValue } from "../../sequence/schema";
import type { Doc } from "../server";
import {
  type First,
  Field,
  type Recorded,
  type Row,
  type Stored,
  type Submitted,
  type Written,
} from "./field";
import { Addressed } from "./addressed";
import { Authors } from "./authors";
import { Dictionary, type Entry, type Last } from "./dictionary";
import { type Logged, Records, writerTie } from "./records";
import { Imprint } from "./imprint";
import { Bodies } from "./bodies";
import { Folds, type Applied } from "./folds";
import { type Fields, type Patch, type Store, sameAddress, stored } from "./store";
import { FIRST, type Pair, type Version, sameVersion, unseeded } from "./version";
import type {
  Collected,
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
import type { Lag } from "../../../../../docs/spec/fields/sequencer.yaml";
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

/** {@link Collected} */
const ALL = -1;

interface Writer {
  readonly writer: string;
  readonly index: number;
  readonly tie: ReturnType<typeof writerTie>;
  readonly sent: boolean;
  readonly taken: readonly {
    readonly submitted: Submitted;
    readonly counter: number;
    readonly ops: readonly Edited[];
  }[];
}

export interface Asked {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly kind: Kind;
  readonly value?: Value;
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
    }
  | { readonly kind: "collected" };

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
  > &
    Patch<"chunkHeads">;
  readonly mapped: Mapped | undefined;
}

/** {@link Ranged} */
type Owes = { readonly bytesWritten: number; readonly documentsWritten: number };

export class Folder {
  /** {@link Holding} */
  #wrote: { readonly digest: string; readonly handed: string } | undefined;
  /** {@link Ranged} */
  #unclosed: Unclosed | undefined;
  /** docs/spec/sync/peers.yaml, Folded */
  readonly #taken: Taken[] = [];
  /** {@link Indexed} */
  readonly #entries = new Map<string, Entry>();
  #head: { readonly last?: Last } | null = null;
  readonly #landed: Applied[] = [];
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
      await this.store.patch("chunkNames", name, { folded: entry.folded });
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
    const { index, name, folded } =
      last?.writer === writer ? last : ((await this.#entry(field.field, writer)) ?? {});
    if (index === undefined) throw new EmbeddedInvariantError("chunked: a folded writer unindexed");
    this.#head = {
      last: {
        writer,
        index,
        folded: Math.max(folded ?? counter, counter),
        ...(name === undefined ? {} : { name }),
      },
    };
  }

  /** {@link Collected} {@link Lag} */
  async #orphans(asked: Asked, control: Stored | null): Promise<Answer> {
    if (control !== null) {
      for (const doc of await this.store.bodies(asked.field))
        await this.store.delete("chunkBodies", doc._id);
      if (control.parts !== undefined) {
        const bodies = new Bodies(this.store, asked.field);
        bodies.delete(0);
        await bodies.flush();
      }
      for (const doc of await this.store.maps(asked.field, ALL))
        await this.store.delete("chunkMaps", doc._id);
      for (const doc of await this.store.names(asked.field))
        await this.store.delete("chunkNames", doc._id);
      await this.store.delete("chunkHeads", control._id);
    }
    return { kind: "collected" };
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
    for (const { inc, map } of first.maps) {
      await this.store.insert("chunkMaps", {
        field,
        inc,
        version: first.control.version.counter,
        map: stored(map),
      });
      this.#map(inc, map.byteLength);
    }
  }

  /** {@link Floor} */
  #map(inc: number, bytes: number): void {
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
  get outweighed(): boolean {
    return this.#unclosed !== undefined;
  }

  /** {@link Floor}, {@link Ranged} */
  static async leave(this: void, folders: readonly Folder[]): Promise<void> {
    for (const folder of folders) {
      const unclosed = folder.#unclosed;
      if (unclosed === undefined) continue;
      await folder.#close(unclosed, unclosed.mapped, false);
      folder.#unclosed = undefined;
    }
  }

  /** {@link Floor}, {@link Ranged} */
  static async retire(
    this: void,
    store: Store,
    fields: Iterable<string>,
    owed: Partial<Usage>,
  ): Promise<void> {
    for (const field of new Set(fields)) {
      const stored = await store.head(field);
      if (stored?.mapped === undefined || stored.mapped.weight <= stored.weight) continue;
      const { mapped, weight, version } = stored;
      const { retired, whole } = Folder.#left(stored, {}, mapped);
      const left = await new Folder(store).#retire(
        { field, mapped, weight, version },
        await store.room(Meter.plus(owed, whole)),
        await store.room(Meter.plus(owed, retired)),
      );
      if (left.retired)
        await store.patch("chunkHeads", stored._id, { mapped: left.mapped, folds: undefined });
    }
  }

  /** {@link Floor}, {@link Ranged} */
  static async close(this: void, folders: readonly Folder[], owed: Partial<Usage>): Promise<void> {
    let { bytesWritten = 0, documentsWritten = 0 } = owed;
    const waiting = folders.flatMap((folder) => {
      const unclosed = folder.#unclosed;
      if (unclosed === undefined) return [];
      const { retired, whole } = Folder.#left(unclosed.control, unclosed.patch, unclosed.mapped);
      bytesWritten += whole.bytesWritten;
      documentsWritten += whole.documentsWritten;
      return [{ folder, unclosed, retired, whole }];
    });
    for (const { folder, unclosed, retired, whole } of waiting) {
      bytesWritten -= whole.bytesWritten;
      documentsWritten -= whole.documentsWritten;
      const beside = { bytesWritten, documentsWritten };
      const { field, mapped, patch } = unclosed;
      const left = await folder.#retire(
        { field: field.field, mapped, weight: patch.weight, version: patch.version },
        await folder.store.room(Meter.plus(beside, whole)),
        await folder.store.room(Meter.plus(beside, retired)),
      );
      await folder.#close(unclosed, left.mapped, left.retired);
      folder.#unclosed = undefined;
    }
  }

  /** {@link Ranged} */
  static #left(
    this: void,
    control: Unclosed["control"],
    patch: Patch<"chunkHeads">,
    mapped: Mapped | undefined,
  ): { readonly retired: Owes; readonly whole: Owes } {
    const { weight = 0, least = 0, collected = 0 } = mapped ?? {};
    const owes = (left: Patch<"chunkHeads">): Owes => ({
      bytesWritten: DocumentSize.measure({ ...control, ...patch, ...left }, LIMITS.longestId),
      documentsWritten: 1,
    });
    return {
      retired: owes({ folds: undefined, mapped: { weight, least, collected } }),
      whole: owes({ mapped }),
    };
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

  /** {@link Floor}, {@link Ranged} */
  async #retire(
    {
      field,
      mapped,
      weight,
      version,
    }: { field: string; mapped: Mapped | undefined; weight: number; version: Version },
    first: number,
    room: number,
  ): Promise<{ mapped: Mapped | undefined; retired: boolean }> {
    if (mapped === undefined || mapped.weight <= weight || first < 1 || room < 2)
      return { mapped, retired: false };
    const gone: Doc<"chunkMaps">[] = [];
    let left = mapped.weight;
    let next: number | undefined;
    for await (const doc of this.store.retiring(field, mapped.least)) {
      if (left <= weight || doc.version === version.counter || gone.length === room - 1) {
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

  /** {@link Reseeded} */
  async #replace(field: string, control: Stored): Promise<number> {
    let dropped = 0;
    for (const doc of await this.store.bodies(field))
      if (doc.address !== undefined || (doc.inc !== 0 && doc.inc <= control.next)) {
        await this.store.delete("chunkBodies", doc._id);
        dropped += doc.chunk.byteLength;
      }
    for (const doc of await this.store.maps(field, ALL))
      if (doc.address !== undefined || doc.inc <= control.next)
        await this.store.delete("chunkMaps", doc._id);
    return dropped;
  }

  /** {@link Settled} */
  async run(asked: Asked, read?: Stored | null): Promise<Answer> {
    const answer = await this.fold(asked, read);
    await Folder.close([this], {});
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
    const bodies = new Bodies(this.store, asked.field, born);
    const own = asked.own ?? [];
    let opened: { control: Omit<Fields<"chunkHeads">, "weight">; field: Field | undefined };
    if (stored === null) {
      if (asked.value === undefined) return await this.#orphans(asked, null);
      if (own.length === 0) return { kind: "idle" };
      opened = await this.#start(asked, asked.read ?? asked.value, bodies, asked.digest);
    } else {
      if (asked.value === undefined) return await this.#orphans(asked, stored);
      const read =
        asked.read !== undefined &&
        (asked.viewed === undefined || asked.viewed === stored.version.counter)
          ? asked.read
          : asked.value;
      const row: Row =
        read === (asked.read ?? asked.value)
          ? { kind: "value", value: read, digest: asked.digest }
          : { kind: "value", value: read };
      opened = {
        control: stored,
        field: await Field.open(this.store, asked.field, asked.kind, row, stored),
      };
    }
    const { control, field } = opened;
    if (field === undefined) throw new EmbeddedInvariantError("chunked: a control unread");
    if (asked.value === undefined) return await this.#orphans(asked, stored);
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
      weight -= await this.#replace(asked.field, stored);
      await this.#lay(first, asked.field);
    }
    const chain = field.chain;
    for (const adoption of chain)
      if ((await this.#index(field, adoption.writer.hex, given, true)) !== adoption.index)
        throw new EmbeddedInvariantError("chunked: an adoption's index given apart");
    let changed = first !== undefined || (field.raw && field.digest(from) !== control.digest);
    if (chain.length > 0) {
      await this.#write(
        field,
        await field.finish(counter),
        field.state.head !== undefined,
        bodies,
        counter,
      );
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
              : chain.map((adoption) => ({
                  index: adoption.index,
                  ops: Folder.#ordered(field.kind, adoption.edits),
                }))
            : await this.#past(field, asked.value, given);
      const [only, ...more] = own;
      const owners: Writer[] = [];
      for (const owned of own) owners.push(await this.#own(field, owned, given, bound));
      const submitted = owners.flatMap(({ taken }) => taken.map((each) => each.submitted));
      for (const { index, ops } of past)
        if (ops.length > 0) submitted.push({ edits: ops, own: index, judge: "bytes" });
      const recorded = submitted.length === 0 ? [] : await field.write(submitted, counter);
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
      if (past.length > 0 && from !== asked.value) row = asked.value;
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
    const value = await field.value(row);
    const folded = await field.finish(counter);
    const text =
      field.kind.kind === "text"
        ? folded.find((each) => each.address.length === 0)?.folded
        : undefined;
    const [keyed] = sent?.records ?? [];
    const version: Version = {
      counter,
      nonce:
        sent === undefined ||
        keyed === undefined ||
        text === undefined ||
        text.maps.length > 0 ||
        field.next !== control.next
          ? this.store.nonce()
          : new Imprint(keyed.seed).version(
              control.version,
              sent.index,
              sent.records.map(({ rows }) => rows),
              Folds.entries([...text.chunks].sort((left, right) => left.inc - right.inc)),
            ),
    };
    const handed = field.digest(asked.value);
    const digested = field.digest(value);
    const named = !outside && digested === laid;
    const shown = outside || (digested !== handed && !named);
    const entered = shown || stored !== null;
    const placed = field.state;
    await this.#write(field, folded, placed.head !== undefined, bodies, counter);
    const state = bodies.state(placed.encode(), control.parts);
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
      ...(first === undefined
        ? {}
        : {
            seed: field.control.seed,
            seeded: field.control.seeded,
            adopted: field.control.adopted,
          }),
    };
    const head = { ...control, ...patch, folds: new ArrayBuffer(0), mapped };
    const folds = !followed
      ? undefined
      : Folds.decode(control).keep(
          {
            digest: starting ? field.digest(from) : control.digest,
            next: control.next,
            entries: Folds.entries(text?.chunks ?? []),
            whole: folded.every((each) => each.folded.maps.length === 0),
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
    if (mapped === undefined || mapped.weight <= weight || field.kind.kind !== "text")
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
  async #past(
    field: Field,
    value: Value,
    given: Given,
  ): Promise<{ readonly index: number; readonly ops: Edited[] }[]> {
    const late = field.chain.length;
    await field.adopted(value, given.n);
    const out = [];
    for (const adoption of field.chain.slice(late)) {
      if ((await this.#index(field, adoption.writer.hex, given, true)) !== adoption.index)
        throw new EmbeddedInvariantError("chunked: an adoption's index given apart");
      out.push({ index: adoption.index, ops: Folder.#ordered(field.kind, adoption.edits) });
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
    const records = Records.decode(row.records, row.writer).records;
    const own = await this.#index(field, row.writer, given);
    const rooms = await this.#rooms(row.writer, records);
    const tie = writerTie(row.writer);
    let sent = records.length > 0 && row.sent?.length === records.length;
    const taken: Writer["taken"][number][] = [];
    for (const record of records) {
      this.#taken.push(Folder.#took(row.writer, record.record, rooms));
      await this.#feed(field, row.writer, record.counter);
      if (record.retracted === true) {
        sent = false;
        continue;
      }
      const edits = Records.folded(record);
      const rank = rooms?.get(record.record)?.rank;
      const submitted = { edits, own, rank, judge: "held" as const, limit: bound };
      taken.push({ submitted, counter: record.counter, ops: record.ops });
    }
    return { writer: row.writer, index: own, tie, sent, taken };
  }

  /** {@link Hold} {@link Flipped} */
  #settled(
    { writer, index, tie, sent, taken }: Writer,
    recorded: readonly Recorded[],
  ): number | undefined {
    let landed = sent;
    for (const [at, { submitted, counter, ops }] of taken.entries()) {
      const ran = recorded[at];
      if (ran === undefined) throw new EmbeddedInvariantError("chunked: a record with no outcome");
      if (ran.refused === "held") throw new ConvexError({ code: FLIPS.held });
      if (ran.refused === "over") throw new ConvexError({ code: FLIPS.bound });
      if (submitted.edits.length === 0) continue;
      const { refused: _, floored, ...applied } = ran;
      if (Hex.encode(Addressed.encode(applied.ops, tie)) !== Hex.encode(Addressed.encode(ops, tie)))
        landed = false;
      const { rank } = submitted;
      this.#landed.push({
        writer,
        index,
        counter,
        ...applied,
        ...(rank === undefined || !floored ? {} : { rank }),
      });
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

  /** {@link Hold} */
  static #ordered(this: void, kind: Kind, edits: readonly Edited[]): Edited[] {
    return edits
      .map((edited) => ({
        ...edited,
        ops: edited.ops.filter((op) => !Folder.#commuting(kind, op)),
      }))
      .filter((edited) => edited.ops.length > 0);
  }

  /** {@link LastLaw} */
  static #commuting(this: void, kind: Kind, op: Op): boolean {
    switch (op.kind) {
      case "insert":
      case "delete":
      case "put":
      case "drop":
      case "nest":
        return true;
      case "keyed":
        return kind.kind === "count" && op.edit.kind === "count";
      case "ahead":
        return Folder.#commuting(kind, op.op);
      case "mark":
      case "move":
      case "set":
      case "hang":
        return false;
    }
  }

  /** {@link Composed} */
  async #gone(field: Field, bodies: Bodies): Promise<void> {
    const gone = field.gone();
    if (gone.length === 0) return;
    for (const { container } of gone) {
      const item = container.housed;
      for (const entry of container.router.entries)
        if (entry.version > 0) bodies.delete(entry.inc, item);
      for (const shelf of [...container.index.shelves, ...container.valued.shelves])
        if (shelf.version > 0) bodies.delete(shelf.number, item);
    }
    for (const doc of await this.store.maps(field.field, ALL))
      if (gone.some(({ container }) => sameAddress(doc.address, container.housed)))
        await this.store.delete("chunkMaps", doc._id);
  }

  /** {@link Parted} {@link Repointed} */
  async #write(
    field: Field,
    written: readonly Written[],
    inline: boolean,
    bodies: Bodies,
    counter: number,
  ): Promise<void> {
    const head = field.router.first;
    const name = field.field;
    let wrote = false;
    for (const { address, folded, container } of written) {
      const item = container.housed;
      for (const chunk of folded.chunks) {
        const headed = address.length === 0 && chunk.inc === head;
        if (headed && inline) continue;
        bodies.write(chunk.inc, container.bytes(chunk.inc), item);
        wrote ||= headed;
      }
      for (const ids of folded.ids) bodies.write(ids.number, container.bytes(ids.number), item);
      for (const slots of folded.slots)
        bodies.write(slots.number, container.bytes(slots.number), item);
      for (const values of folded.applied.written)
        bodies.write(values.number, container.bytes(values.number), item);
      for (const number of folded.applied.dropped) bodies.delete(number, item);
      for (const map of folded.maps) {
        const out = new Bytes();
        map.write(out);
        const bytes = out.finish();
        await this.store.insert("chunkMaps", {
          field: name,
          ...(item === undefined ? {} : { address: [...item] }),
          inc: map.inc,
          version: counter,
          map: stored(bytes),
        });
        if (item === undefined) this.#map(map.inc, bytes.byteLength);
        bodies.delete(map.inc, item);
      }
    }
    await this.#gone(field, bodies);
    if (head === undefined) return;
    if (inline && field.inlined !== head) bodies.delete(head);
    else if (!inline && !wrote && field.inlined === head) {
      const root = field.parts[0]?.container;
      if (root !== undefined) bodies.write(head, root.bytes(head));
    }
    field.inlined = inline ? head : undefined;
  }
}
