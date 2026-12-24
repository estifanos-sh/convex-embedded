/** {@link Born} {@link Prepared} {@link Versioned} {@link Flipped} */
import { ConvexError, type Value } from "convex/values";

import { EmbeddedInvariantError } from "../../lib/error";
import type { Usage } from "../../lib/limit";
import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import { Meter } from "../meter";
import { Writer as Bytes } from "../../lib/writer";
import type { Edited } from "../../sequence/chunk/fold";
import type { Op } from "../../sequence/chunk/op";
import type { Rank } from "../../sequence/chunk/rank";
import { type Kind, unnamedValue } from "../../sequence/schema";
import type { Doc, Id } from "../server";
import { Lines } from "../sequenced/lines";
import { type Past, pastOrder } from "../sequenced/log";
import { type First, Field, type Judged, type Row, type Stored, type Written } from "./field";
import { Own } from "./own";
import { type Logged, Records } from "./records";
import { Bodies } from "./bodies";
import { type Filed, Folds, type Landed } from "./folds";
import { type Fields, type Patch, type Store, sameAddress, stored } from "./store";
import { type Cursor, FIRST, type Pair, UNFOLDED, type Version, sameVersion } from "./version";
import type {
  Collected,
  Flipped,
  Hold,
  Named,
  Parted,
  Prepared,
  Raw,
  Repointed,
  Reseeded,
  Settled,
  Slice,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Born, Floor, Last, Versioned, Cut } from "../../../../../docs/spec/fields/merge.yaml";
import type { Ranged } from "../../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Placed, Folded } from "../../../../../docs/spec/sync/peers.yaml";
import type { Lag } from "../../../../../docs/spec/fields/sequencer.yaml";
import type { Composed } from "../../../../../docs/spec/fields/kinds.yaml";

/** {@link Flipped} */
export const FLIPS = {
  held: "EMBEDDED_INVARIANT",
  /** docs/spec/fields/log.yaml, Unlanded */
  seed: "EMBEDDED_REJECTED",
  bound: "EMBEDDED_INADMISSIBLE",
  /** docs/spec/runtime/limits/fields.yaml, Depth */
  limit: "EMBEDDED_INADMISSIBLE",
  /** {@link Raw} */
  raw: "EMBEDDED_REJECTED",
  /** {@link Settled} */
  invariant: "EMBEDDED_INVARIANT",
} as const;
export type Flip = keyof typeof FLIPS;

/** {@link Settled} */
export const ROWS = 1024;

/** {@link Hold} */
const END = 2n ** 63n - 2n;

/** {@link Collected} */
const ALL = -1;

export interface Asked {
  readonly field: string;
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly kind: Kind;
  readonly value?: Value;
  readonly rest: number;
  readonly entry?: Version;
  /** {@link Slice} */
  readonly cut?: Past;
  /** {@link Slice} */
  readonly slice?: { readonly rows: readonly Doc<"chunkRows">[]; readonly more: boolean };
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
  readonly named?: { readonly writer: string; readonly index: number; readonly version: Version };
}

/** {@link Hold} */
export interface Owned {
  readonly writer: string;
  readonly records: ArrayBuffer;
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
      readonly records: number;
      readonly flipped: number;
      readonly more: boolean;
    }
  | { readonly kind: "collected"; readonly flipped: number; readonly more: boolean };

interface Given {
  n: number;
  floored: boolean;
}

interface Flipped {
  readonly counter: number;
  /** {@link Folded} */
  readonly record: number;
  readonly code: string;
}

const cursorPast = (row: Doc<"chunkRows">): Cursor => ({
  ts: typeof row.ts === "bigint" ? row.ts : 0n,
  seq: row.seq,
});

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
    | "cursor"
  > &
    Patch<"chunkHeads">;
  readonly mapped: Mapped | undefined;
  readonly record: Filed | undefined;
}

/** {@link Ranged} */
type Owes = { readonly bytesWritten: number; readonly documentsWritten: number };

export class Folder {
  #flips = 0;
  /** {@link Holding} */
  #wrote: { readonly digest: string; readonly handed: string } | undefined;
  /** {@link Ranged} */
  #unclosed: Unclosed | undefined;
  #born = false;
  /** {@link Hold} */
  #held = false;
  /** docs/spec/sync/peers.yaml, Folded */
  readonly #taken: Taken[] = [];
  /** {@link Placed} */
  readonly #fed = new Map<string, number>();
  readonly #named = new Map<string, number | undefined>();
  readonly #names = new Map<string, Id<"chunkNames">>();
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

  get held(): boolean {
    return this.#held;
  }

  /** {@link Cut} */
  named(writer: string): number | undefined {
    return this.#named.get(writer);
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

  async #read(field: string, writers: Iterable<string>): Promise<void> {
    const unread = [...new Set(writers)].filter((writer) => !this.#named.has(writer));
    const named = this.#born
      ? []
      : await Promise.all(unread.map((writer) => this.store.name(field, writer)));
    for (const [at, writer] of unread.entries()) {
      const name = named[at];
      this.#named.set(writer, name?.index);
      if (name != null) this.#names.set(writer, name._id);
    }
  }

  async #index(field: Field, writer: string, given: Given, adoption = false): Promise<number> {
    await this.#read(field.field, [writer]);
    const held = this.#named.get(writer);
    if (held !== undefined) return held;
    if (!adoption && !given.floored) {
      given.n = Math.max(given.n, await this.store.floor());
      given.floored = true;
    }
    const index = given.n++;
    const id = await this.store.insert("chunkNames", {
      field: field.field,
      rowId: field.control.rowId,
      writer,
      index,
    });
    this.#named.set(writer, index);
    this.#names.set(writer, id);
    return index;
  }

  #feed(writer: string, counter: number): void {
    this.#fed.set(writer, Math.max(this.#fed.get(writer) ?? counter, counter));
  }

  /** {@link Placed} */
  async #fold(field: string): Promise<void> {
    for (const [writer, folded] of this.#fed) {
      const id = this.#names.get(writer) ?? (await this.store.name(field, writer))?._id;
      if (id === undefined) throw new EmbeddedInvariantError("chunked: a folded writer unnamed");
      await this.store.patch("chunkNames", id, { folded });
    }
    this.#fed.clear();
  }

  async #mark(row: Doc<"chunkRows">, flipped: readonly Flipped[]): Promise<void> {
    if (flipped.length === 0) return;
    this.#flips += flipped.length;
    await this.store.insert("chunkMarkers", {
      writer: row.writer,
      field: row.field,
      flipped: flipped.map(({ counter, code }) => ({ counter, code })),
    });
    for (const { record, code } of flipped) await this.store.flip(row.writer, record, code);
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
      if (control.kept !== undefined) await new Folds(this.store).clear(asked.field);
      await this.store.delete("chunkHeads", control._id);
    }
    const rows = await this.store.rows(asked.field, UNFOLDED, this.store.snapshot, ROWS);
    for (const row of rows) await this.store.delete("chunkRows", row._id);
    return { kind: "collected", flipped: this.#flips, more: rows.length >= ROWS };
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
      await folder.#close({ ...unclosed, record: undefined }, unclosed.mapped, false);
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
      if ((await store.oldest(field, stored.cursor)) !== null) continue;
      const { mapped, weight, version } = stored;
      const { retired } = Folder.#left({ control: stored, patch: {}, mapped, record: undefined });
      const room = await store.room(Meter.plus(owed, retired));
      const left = await new Folder(store).#retire({ field, mapped, weight, version }, room, room);
      if (left.retired) await store.patch("chunkHeads", stored._id, { mapped: left.mapped });
    }
  }

  /** {@link Floor}, {@link Ranged} */
  static async close(this: void, folders: readonly Folder[], owed: Partial<Usage>): Promise<void> {
    let { bytesWritten = 0, documentsWritten = 0 } = owed;
    const waiting = folders.flatMap((folder) => {
      const unclosed = folder.#unclosed;
      if (unclosed === undefined) return [];
      const { retired, whole } = Folder.#left(unclosed);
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
    {
      control,
      patch,
      mapped,
      record,
    }: Pick<Unclosed, "control" | "mapped" | "record"> & { readonly patch: Patch<"chunkHeads"> },
  ): { readonly retired: Owes; readonly whole: Owes } {
    const { weight = 0, least = 0, collected = 0 } = mapped ?? {};
    const head = { ...control, ...patch };
    const retired = {
      bytesWritten: DocumentSize.measure(
        { ...head, mapped: { weight, least, collected } },
        LIMITS.longestId,
      ),
      documentsWritten: 1,
    };
    if (record === undefined) return { retired, whole: retired };
    const kept = control.kept ?? { weight: 0, oldest: 0 };
    const bytesWritten =
      DocumentSize.measure({ ...head, kept, mapped }, LIMITS.longestId) +
      DocumentSize.measure(record, LIMITS.longestId);
    return { retired, whole: { bytesWritten, documentsWritten: 2 } };
  }

  /** {@link Floor} */
  async #close(
    { stored, control, patch, record }: Unclosed,
    mapped: Mapped | undefined,
    retired: boolean,
  ): Promise<void> {
    const kept =
      record === undefined || retired
        ? control.kept
        : await new Folds(this.store).write(record, { kept: control.kept, weight: patch.weight });
    const written = { ...patch, kept, mapped };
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
  async run(asked: Asked, read?: Stored | null, refused?: Flip): Promise<Answer> {
    const answer = await this.fold(asked, read, refused);
    await Folder.close([this], {});
    return answer;
  }

  /** {@link Settled} {@link Raw} {@link Reseeded} {@link Ranged} */
  async fold(asked: Asked, read?: Stored | null, refused?: Flip): Promise<Answer> {
    const stored = read === undefined ? await this.store.head(asked.field) : read;
    const born = stored === null;
    if (asked.named !== undefined && sameVersion(asked.named.version, FIRST))
      throw new EmbeddedInvariantError("chunked: a dictionary index taken at the first version");
    if (
      stored !== null &&
      asked.named !== undefined &&
      sameVersion(stored.version, asked.named.version)
    )
      this.#named.set(asked.named.writer, asked.named.index);
    const bodies = new Bodies(this.store, asked.field, born);
    const own = asked.own ?? [];
    let opened: { control: Omit<Fields<"chunkHeads">, "weight">; field: Field | undefined };
    if (stored === null) {
      if (asked.value === undefined) return await this.#orphans(asked, null);
      if (
        own.length === 0 &&
        (asked.slice === undefined
          ? (await this.store.oldest(asked.field, UNFOLDED)) === null
          : asked.slice.rows.length === 0)
      )
        return { kind: "idle" };
      opened = await this.#start(asked, asked.read ?? asked.value, bodies, asked.digest);
      this.#born = true;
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
    const ordered = own.some((row) => !Folder.commutes(field.kind, row));
    const rows =
      asked.slice === undefined
        ? await this.store.rows(
            asked.field,
            control.cursor,
            ordered ? END : this.store.snapshot,
            ROWS,
          )
        : asked.slice.rows.filter((row) => pastOrder(cursorPast(row), control.cursor) > 0);
    await this.#read(
      asked.field,
      rows.map((row) => row.writer),
    );
    let cursor: Cursor = control.cursor;
    let applied = 0;
    let more = asked.slice?.more ?? rows.length >= ROWS;
    const bound = LIMITS.documentBytes - asked.rest;
    for (const row of rows) {
      const own = await this.#index(field, row.writer, given);
      const decoded = Records.decode(row.records, row.writer);
      const records = decoded.records;
      const rooms = await this.#rooms(row.writer, records);
      const resumed = row.ts === control.cursor.ts && row.seq === control.cursor.seq + 1;
      const through = (resumed ? control.cursor.through : undefined) ?? Number.NEGATIVE_INFINITY;
      const flipped: Flipped[] = [];
      let last: number | undefined;
      for (const record of records) {
        if (record.counter <= through) continue;
        if (asked.cut !== undefined && pastOrder(Lines.key(row, record.counter), asked.cut) > 0)
          break;
        applied += 1;
        last = record.counter;
        this.#taken.push(Folder.#took(row.writer, record.record, rooms));
        this.#feed(row.writer, record.counter);
        changed = true;
        if (record.retracted === true || Own.replaced(field, row)) continue;
        const ops = Records.folded(record);
        let flip: Flip | undefined;
        if (refused !== undefined) flip = refused;
        else if (row.seed !== undefined && row.seed !== field.control.seed) flip = "seed";
        else if (field.raw) flip = "raw";
        else {
          await field.need(ops, own);
          const judged: Judged = await field.judge(ops, own);
          if (judged.held) flip = "held";
          else if (judged.bytes > bound) flip = "bound";
          else {
            const rank = rooms?.get(record.record)?.rank;
            const refused = await field.apply(ops, own, judged, rank);
            if (refused !== undefined) flip = "limit";
            else if (ops.length > 0)
              this.#landed.push({
                writer: row.writer,
                index: own,
                counter: record.counter,
                ops: field.applied,
                ...(rank === undefined ? {} : { rank }),
              });
          }
        }
        if (flip !== undefined && refused === undefined) Folder.#refuse(flip);
        if (flip !== undefined)
          flipped.push({ counter: record.counter, record: record.record, code: FLIPS[flip] });
      }
      await this.#mark(row, flipped);
      const whole = last === undefined || last >= decoded.last;
      if (whole && last !== undefined) {
        await this.store.delete("chunkRows", row._id);
        cursor = cursorPast(row);
      } else if (last !== undefined) {
        cursor = { ...cursorPast(row), seq: row.seq - 1, through: last };
        await this.store.patch("chunkRows", row._id, { through: last });
        more = true;
        break;
      } else {
        more = true;
        break;
      }
    }
    let row = from;
    if (!more && own.length > 0 && !(await this.store.narrowed(asked.table, asked.rowId))) {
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
      for (const owned of own) await this.#own(field, owned, given, bound);
      for (const { index, ops } of past) {
        if (ops.length === 0) continue;
        await field.need(ops, index);
        if ((await field.apply(ops, index, await field.judge(ops, index))) !== undefined)
          throw new EmbeddedInvariantError("chunked: an adoption's ops refused again");
      }
      if (past.length > 0 && from !== asked.value) row = asked.value;
      changed = true;
      this.#held = true;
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
    const version: Version = { counter, nonce: this.store.nonce() };
    const handed = field.digest(asked.value);
    const digested = field.digest(value);
    const named = !outside && digested === laid;
    const shown = outside || (digested !== handed && !named);
    const entered = shown || stored !== null;
    const placed = field.state;
    await this.#write(field, folded, placed.head !== undefined, bodies, counter);
    await this.#fold(asked.field);
    const state = bodies.state(placed.encode(), control.parts);
    weight += (await bodies.flush()) + state.state.byteLength;
    const starting = sameVersion(control.version, FIRST);
    const followed = (starting || chain.length === 0) && !field.raw && field.next === control.next;
    const mapped = this.#carried(
      stored === null || first !== undefined ? undefined : stored.mapped,
    );
    const digest = named ? handed : digested;
    const unclosed: Unclosed = {
      field,
      stored,
      control,
      mapped,
      record: followed
        ? Folds.filed(
            asked.field,
            {
              from: control.version,
              version,
              next: control.next,
              digest: starting ? field.digest(from) : control.digest,
              entries: Folds.entries(
                field.kind.kind === "text"
                  ? (folded.find((each) => each.address.length === 0)?.folded.chunks ?? [])
                  : [],
              ),
            },
            this.#landed,
            weight,
          )
        : undefined,
      patch: {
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
        cursor,
        ...(first === undefined
          ? {}
          : {
              seed: field.control.seed,
              seeded: field.control.seeded,
              adopted: field.control.adopted,
            }),
      },
    };
    if (
      mapped === undefined ||
      mapped.weight <= weight ||
      field.kind.kind !== "text" ||
      (await this.store.oldest(field.field, cursor)) !== null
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
      records: applied,
      flipped: this.#flips,
      more,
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
  async #own(field: Field, row: Owned, given: Given, bound: number): Promise<void> {
    if (Own.replaced(field, row) || (row.seed !== undefined && row.seed !== field.control.seed))
      throw new ConvexError({ embeddedRekey: true });
    if (field.raw) throw new ConvexError({ code: FLIPS.raw });
    const records = Records.decode(row.records, row.writer).records;
    const own = await this.#index(field, row.writer, given);
    const rooms = await this.#rooms(row.writer, records);
    for (const record of records) {
      this.#taken.push(Folder.#took(row.writer, record.record, rooms));
      this.#feed(row.writer, record.counter);
      if (record.retracted === true) continue;
      const ops = Records.folded(record);
      await field.need(ops, own);
      const judged = await field.judge(ops, own);
      if (judged.held) throw new ConvexError({ code: FLIPS.held });
      if (judged.bytes > bound) throw new ConvexError({ code: FLIPS.bound });
      const rank = rooms?.get(record.record)?.rank;
      const refused = await field.apply(ops, own, judged, rank);
      if (refused !== undefined) throw new ConvexError({ code: FLIPS.limit });
      if (ops.length > 0)
        this.#landed.push({
          writer: row.writer,
          index: own,
          counter: record.counter,
          ops: field.applied,
          ...(rank === undefined ? {} : { rank }),
        });
    }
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

  /** {@link Last}, {@link Versioned} */
  static commutes(this: void, kind: Kind, row: Owned): boolean {
    return Records.decode(row.records, row.writer).records.every((record) =>
      Records.folded(record).every((edited) =>
        edited.ops.every((op) => Folder.#commuting(kind, op)),
      ),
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

  /** {@link Last} */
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

  /** {@link Settled}  {@link Cut} */
  static #refuse(this: void, flip: Flip): never {
    throw new ConvexError({ code: FLIPS[flip], embeddedFlip: true });
  }

  /** {@link Settled} */
  static flip(this: void, code: string | undefined): Flip | undefined {
    if (code === undefined) return undefined;
    const flips: readonly Flip[] = ["held", "seed", "bound", "limit", "raw", "invariant"];
    const flip = flips.find((each) => FLIPS[each] === code);
    if (flip === undefined) throw new EmbeddedInvariantError(`chunked: a settle flips by ${code}`);
    return flip;
  }

  /** {@link Settled} */
  static flipped(this: void, error: unknown): string | undefined {
    if (!(error instanceof ConvexError) || typeof error.data !== "object" || error.data === null)
      return undefined;
    const code: unknown = Reflect.get(error.data, "code");
    return Reflect.get(error.data, "embeddedFlip") === true && typeof code === "string"
      ? code
      : undefined;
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
    for (const { address, folded, applied, container } of written) {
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
      for (const values of applied.written)
        bodies.write(values.number, container.bytes(values.number), item);
      for (const number of applied.dropped) bodies.delete(number, item);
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
